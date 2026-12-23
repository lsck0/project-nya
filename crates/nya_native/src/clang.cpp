// The C++ side of the clang facade, `clang.rs`: one C header read by the linked clang for one target into flat tables
// of plain C structs, R-304. Every file clang opens comes through one callback, so the caller's file system is the only
// one a bind reads, COMPILER_SPEC, Deterministic simulation with seeds and faults.
//
// A header is read twice: preprocessed, for the macros its include root defines, then parsed with one declaration per
// object-like macro behind it, `__auto_type nya_value_<n> = (NAME);`, whose initializer clang evaluates. Layouts are
// clang's own record layouts; nothing here computes one.

#include <algorithm>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "clang/AST/ASTConsumer.h"
#include "clang/AST/ASTContext.h"
#include "clang/AST/Attr.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/RecordLayout.h"
#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "clang/Frontend/FrontendActions.h"
#include "clang/Lex/MacroInfo.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/StringSet.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/VirtualFileSystem.h"

namespace {

// ------------------------------------------------------------------------------------------------------------ tables

constexpr uint32_t NONE = UINT32_MAX;

// The tables `clang.rs` mirrors field for field, its const asserts holding each size to the one asserted here.
struct Text {
    uint32_t start;
    uint32_t length;
};

struct Symbol {
    Text name;
    uint32_t file;
    uint32_t offset;
    // The expansion location's offset in clang's one address space of all files, which grows in include order.
    uint32_t order;
    // Whether the declaration stands under the include root.
    uint32_t is_bound;
};

enum TypeKind : uint8_t {
    TYPE_UNSUPPORTED,
    TYPE_VOID,
    TYPE_BOOL,
    TYPE_CHAR,
    TYPE_SIGNED_CHAR,
    TYPE_UNSIGNED_CHAR,
    TYPE_SHORT,
    TYPE_UNSIGNED_SHORT,
    TYPE_INT,
    TYPE_UNSIGNED_INT,
    TYPE_LONG,
    TYPE_UNSIGNED_LONG,
    TYPE_LONG_LONG,
    TYPE_UNSIGNED_LONG_LONG,
    TYPE_INT128,
    TYPE_UNSIGNED_INT128,
    TYPE_FLOAT16,
    TYPE_FLOAT,
    TYPE_DOUBLE,
    TYPE_POINTER,
    TYPE_ARRAY,
    TYPE_FLEXIBLE_ARRAY,
    TYPE_VECTOR,
    TYPE_FUNCTION,
    TYPE_RECORD,
    TYPE_ENUM,
    TYPE_ALIAS,
};

enum AliasAlignment : uint32_t { ALIAS_ALIGNED, ALIAS_ALIGNED_LESS, ALIAS_ALIGNED_MORE };

enum TypeFlag : uint8_t {
    TYPE_CONST = 1,
    TYPE_VOLATILE = 2,
    TYPE_VARIADIC = 4,
    // A function called by another convention than the target's C one.
    TYPE_FOREIGN_CONVENTION = 8,
    // A function whose declarations say nothing of its parameters, `int f()`.
    TYPE_UNPROTOTYPED = 16,
    // A typedef whose own attribute aligns it less than its type.
    TYPE_UNDERALIGNED = 32,
};

struct Type {
    uint8_t kind;
    uint8_t flags;
    uint16_t padding;
    // The pointee, the element, the result, the row of the record, enum or alias, or an unsupported type's text start.
    uint32_t first;
    // A function's first parameter type, an unsupported type's text length.
    uint32_t second;
    // An array's or vector's elements, a function's parameters.
    uint32_t count;
};

struct Field {
    Text name;
    uint64_t offset_bits;
    uint32_t type;
    // A bit-field's width, else `NONE`.
    uint32_t bits;
    uint64_t size_bytes;
    // The alignment the field asks for by itself, its own attribute or its typedef's included, and its type's alone.
    uint32_t align_bytes;
    uint32_t type_align_bytes;
};

struct Record {
    Symbol symbol;
    uint64_t size_bytes;
    uint64_t align_bytes;
    uint32_t fields_start;
    uint32_t fields_count;
    uint8_t is_union;
    uint8_t is_complete;
    // Whether an attribute or a zero-width bit-field moves a bit-field from where C's rules put it.
    uint8_t is_irregular;
    // Whether neither a tag nor a typedef names it.
    uint8_t is_anonymous;
    // Whether C passes it by value as its first field.
    uint32_t is_transparent;
};

struct Enumerator {
    Text name;
    uint64_t value;
};

struct Enum {
    Symbol symbol;
    uint32_t integer;
    uint32_t enumerators_start;
    uint32_t enumerators_count;
    uint32_t is_anonymous;
};

struct Alias {
    Symbol symbol;
    uint32_t type;
    // How far its own attribute aligns it from its type.
    uint32_t alignment;
};

struct Parameter {
    Text name;
};

struct Function {
    Symbol symbol;
    // The symbol the linker sees, an `asm` label's when the declaration carries one.
    Text link_name;
    // A local function's definition under a name a linker sees, empty for any other.
    Text wrapper;
    uint32_t type;
    uint32_t parameters_start;
    uint32_t parameters_count;
    uint8_t is_variable;
    // Whether the header gives the body or the linkage is internal, so no library exports it.
    uint8_t is_local;
    // Whether a variable is one C never writes.
    uint8_t is_constant;
    uint8_t padding;
};

// `MACRO_FORMLESS` is a constant no other kind holds: a pointer, an infinity, a wide string, 128 bits.
enum MacroKind : uint32_t { MACRO_FUNCTION_LIKE, MACRO_UNEVALUATED, MACRO_INTEGER, MACRO_FLOAT, MACRO_STRING, MACRO_FORMLESS };

struct Macro {
    Symbol symbol;
    // The integer's two's complement bits or the `double`'s.
    uint64_t bits;
    Text text;
    uint32_t kind;
    uint32_t type;
    // The width of the `INT<n>_C` or `UINT<n>_C` it was written through, 0 for none.
    uint32_t fixed_bits;
    uint32_t padding;
};

struct Finding {
    Text message;
    uint32_t file;
    uint32_t offset;
};

static_assert(sizeof(Symbol) == 24 && sizeof(Type) == 16 && sizeof(Field) == 40 && sizeof(Record) == 56);
static_assert(sizeof(Enumerator) == 16 && sizeof(Enum) == 40 && sizeof(Alias) == 32 && sizeof(Parameter) == 8);
static_assert(sizeof(Function) == 56 && sizeof(Macro) == 56 && sizeof(Finding) == 16);

struct Slice {
    const void *start;
    size_t count;
};

struct Tables {
    Slice text, files, types, type_lists, records, fields, enums, enumerators, aliases, functions, parameters, macros,
        findings;
};

struct Header {
    std::string text;
    std::vector<Text> files;
    std::vector<Type> types;
    std::vector<uint32_t> type_lists;
    std::vector<Record> records;
    std::vector<Field> fields;
    std::vector<Enum> enums;
    std::vector<Enumerator> enumerators;
    std::vector<Alias> aliases;
    std::vector<Function> functions;
    std::vector<Parameter> parameters;
    std::vector<Macro> macros;
    std::vector<Finding> findings;

    Text text_add(llvm::StringRef added) {
        Text place{static_cast<uint32_t>(text.size()), static_cast<uint32_t>(added.size())};
        text.append(added.data(), added.size());
        return place;
    }

    uint32_t file_find(llvm::StringRef path) {
        for (size_t index = 0; index < files.size(); index++) {
            if (llvm::StringRef(text).substr(files[index].start, files[index].length) == path) {
                return static_cast<uint32_t>(index);
            }
        }
        files.push_back(text_add(path));
        return static_cast<uint32_t>(files.size() - 1);
    }
};

// ------------------------------------------------------------------------------------------------------- file system

enum FileKind : uint32_t { FILE_MISSING, FILE_REGULAR, FILE_DIRECTORY };

struct FileAnswer {
    const char *bytes;
    size_t length;
    uint32_t kind;
};

// The caller's answer for a path, its bytes living until the read ends.
using FileAsk = void (*)(void *context, const char *path, size_t length, FileAnswer *answer);

struct CallerFiles {
    FileAsk ask;
    void *context;
};

constexpr llvm::StringLiteral MAIN_PATH = "/nya-bind/main.c";
constexpr llvm::StringLiteral VALUE_PREFIX = "nya_value_";
// The main file's second line, which stands at the top level only where the header before it is whole, and the line of
// the first macro's value.
constexpr llvm::StringLiteral HEADER_END = "nya_header_end";
constexpr unsigned VALUES_LINE = 3;
// The width of a macro that is no constant, since it expands to `__LINE__` or its like.
constexpr uint32_t USE_DEPENDENT = UINT32_MAX;
// The most `*` and `[` one declarator holds; clang bounds its parentheses alone, and recurses over each.
constexpr unsigned DECLARATOR_DEPTH_MAX = 1000;
// `clang::WRAPPER_PREFIX` of `clang.rs`.
constexpr llvm::StringLiteral WRAPPER_PREFIX = "nya_inline_";

class CallerFile final : public llvm::vfs::File {
public:
    CallerFile(llvm::vfs::Status status, llvm::StringRef bytes) : known(std::move(status)), bytes(bytes) {}

    llvm::ErrorOr<llvm::vfs::Status> status() override { return known; }
    llvm::ErrorOr<std::unique_ptr<llvm::MemoryBuffer>> getBuffer(const llvm::Twine &name, int64_t, bool, bool) override {
        return llvm::MemoryBuffer::getMemBufferCopy(bytes, name);
    }
    std::error_code close() override { return {}; }

private:
    llvm::vfs::Status known;
    llvm::StringRef bytes;
};

class CallerFileSystem final : public llvm::vfs::FileSystem {
public:
    CallerFileSystem(CallerFiles files, std::string main) : files(files), main(std::move(main)) {}

    llvm::ErrorOr<llvm::vfs::Status> status(const llvm::Twine &path) override {
        FileAnswer answer;
        return find(path, answer);
    }

    llvm::ErrorOr<std::unique_ptr<llvm::vfs::File>> openFileForRead(const llvm::Twine &path) override {
        FileAnswer answer;
        auto found = find(path, answer);
        if (!found) return found.getError();
        if (answer.kind != FILE_REGULAR) return std::make_error_code(std::errc::is_a_directory);
        return std::make_unique<CallerFile>(*found, llvm::StringRef(answer.bytes, answer.length));
    }

    llvm::vfs::directory_iterator dir_begin(const llvm::Twine &, std::error_code &error) override {
        error = std::make_error_code(std::errc::operation_not_supported);
        return {};
    }
    std::error_code setCurrentWorkingDirectory(const llvm::Twine &) override {
        return std::make_error_code(std::errc::operation_not_supported);
    }
    llvm::ErrorOr<std::string> getCurrentWorkingDirectory() const override { return std::string("/"); }

private:
    llvm::ErrorOr<llvm::vfs::Status> find(const llvm::Twine &path, FileAnswer &answer) {
        llvm::SmallString<256> shown;
        path.toVector(shown);
        llvm::SmallString<256> clean = shown;
        llvm::sys::path::remove_dots(clean, true);
        answer = {nullptr, 0, FILE_MISSING};
        if (clean == MAIN_PATH) {
            answer = {main.data(), main.size(), FILE_REGULAR};
        } else if (clean == llvm::sys::path::parent_path(MAIN_PATH)) {
            answer.kind = FILE_DIRECTORY;
        } else {
            files.ask(files.context, clean.data(), clean.size(), &answer);
        }
        if (answer.kind == FILE_MISSING) return std::make_error_code(std::errc::no_such_file_or_directory);
        auto id = identities.try_emplace(clean.str(), identities.size() + 1).first->second;
        auto type = answer.kind == FILE_DIRECTORY ? llvm::sys::fs::file_type::directory_file
                                                  : llvm::sys::fs::file_type::regular_file;
        return llvm::vfs::Status(
            shown, llvm::sys::fs::UniqueID(0, id), llvm::sys::TimePoint<>(), 0, 0, answer.length, type,
            llvm::sys::fs::perms::all_read
        );
    }

    CallerFiles files;
    std::string main;
    llvm::StringMap<uint64_t> identities;
};

// ---------------------------------------------------------------------------------------------------------- reading

struct Request {
    llvm::StringRef header;
    llvm::StringRef root;
    std::vector<const char *> arguments;
    CallerFiles files;
};

// A macro of the include root, as the first pass found it.
struct MacroFound {
    std::string name;
    std::string file;
    uint32_t offset;
    uint32_t order;
    bool is_function_like;
    bool is_evaluated;
};

uint32_t order_of(const clang::SourceManager &sources, clang::SourceLocation location) {
    return sources.getExpansionLoc(location).getRawEncoding();
}

// The clean path of the file a location expands in, empty for none.
std::string path_of(const clang::SourceManager &sources, clang::SourceLocation location, uint32_t &offset) {
    offset = 0;
    if (location.isInvalid()) return {};
    auto place = sources.getDecomposedLoc(sources.getExpansionLoc(location));
    auto file = sources.getFileEntryRefForID(place.first);
    if (!file) return {};
    offset = place.second;
    // Clang keeps an include's own spelling, `a/../b.h`; the caller knows the file by its clean path.
    llvm::SmallString<256> clean = file->getName();
    llvm::sys::path::remove_dots(clean, true);
    return clean.str().str();
}

bool is_under(llvm::StringRef path, llvm::StringRef root) {
    return path.consume_front(root) && (root.ends_with("/") || path.starts_with("/"));
}

// Keeps clang's errors in headers; one in a macro's evaluation line only means that clang does not evaluate it.
class Findings final : public clang::DiagnosticConsumer {
public:
    explicit Findings(Header &header) : header(header) {}

    void HandleDiagnostic(clang::DiagnosticsEngine::Level level, const clang::Diagnostic &info) override {
        if (level < clang::DiagnosticsEngine::Error) return;
        uint32_t offset = 0;
        std::string path;
        if (info.hasSourceManager()) path = path_of(info.getSourceManager(), info.getLocation(), offset);
        bool is_main = path == MAIN_PATH.str();
        if (is_main && offset > 0 && level != clang::DiagnosticsEngine::Fatal) {
            auto line = info.getSourceManager().getExpansionLineNumber(info.getLocation());
            if (line >= VALUES_LINE) return;
        }
        llvm::SmallString<128> message;
        info.FormatDiagnostic(message);
        uint32_t file = path.empty() || is_main ? NONE : header.file_find(path);
        header.findings.push_back({header.text_add(message), file, offset});
    }

private:
    Header &header;
};

class MacrosAction final : public clang::PreprocessOnlyAction {
public:
    MacrosAction(llvm::StringRef root, std::vector<MacroFound> &found) : root(root), found(found) {}

    // The first declarator past `DECLARATOR_DEPTH_MAX`.
    std::optional<std::pair<std::string, uint32_t>> too_deep;

    void ExecuteAction() override {
        auto &preprocessor = getCompilerInstance().getPreprocessor();
        preprocessor.setTokenWatcher([this, &preprocessor, depth = 0u](const clang::Token &token) mutable {
            using namespace clang::tok;
            if (token.isOneOf(semi, comma, l_brace, r_brace)) depth = 0;
            if (!token.isOneOf(star, l_square) || ++depth <= DECLARATOR_DEPTH_MAX || too_deep) return;
            uint32_t offset = 0;
            auto path = path_of(preprocessor.getSourceManager(), token.getLocation(), offset);
            too_deep.emplace(std::move(path), offset);
        });
        clang::PreprocessOnlyAction::ExecuteAction();
        auto &sources = preprocessor.getSourceManager();
        // A macro whose own tokens, or those of a macro it names, close or open more than they hold would take the
        // lines behind it along, so it has no evaluation line.
        llvm::StringSet<> unbalanced;
        std::vector<std::pair<std::string, const clang::MacroInfo *>> defined;
        for (const auto &entry : preprocessor.macros()) {
            const clang::MacroInfo *information = preprocessor.getMacroInfo(entry.first);
            if (!information) continue;
            auto name = entry.first->getName().str();
            if (!is_balanced(*information)) unbalanced.insert(name);
            defined.emplace_back(std::move(name), information);
        }
        for (bool is_changed = true; is_changed;) {
            is_changed = false;
            for (const auto &[name, information] : defined) {
                if (unbalanced.contains(name)) continue;
                for (const auto &token : information->tokens()) {
                    auto *identifier = token.getIdentifierInfo();
                    if (!identifier || identifier->getName() == name || !unbalanced.contains(identifier->getName())) {
                        continue;
                    }
                    unbalanced.insert(name);
                    is_changed = true;
                    break;
                }
            }
        }
        for (const auto &[name, information] : defined) {
            uint32_t offset = 0;
            auto path = path_of(sources, information->getDefinitionLoc(), offset);
            // A macro without a value, an include guard among them, is no constant.
            bool is_function_like = information->isFunctionLike();
            if (!is_under(path, root) || (!is_function_like && information->tokens_empty())) continue;
            found.push_back(
                {name, path, offset, order_of(sources, information->getDefinitionLoc()), is_function_like,
                 !is_function_like && !unbalanced.contains(name)}
            );
        }
        std::sort(found.begin(), found.end(), [](const MacroFound &left, const MacroFound &right) {
            return left.order < right.order;
        });
    }

private:
    static bool is_balanced(const clang::MacroInfo &information) {
        std::string open;
        for (const auto &token : information.tokens()) {
            if (token.is(clang::tok::l_paren) || token.is(clang::tok::l_square)) {
                open.push_back(token.is(clang::tok::l_paren) ? ')' : ']');
            } else if (token.is(clang::tok::r_paren) || token.is(clang::tok::r_square)) {
                if (open.empty() || open.back() != (token.is(clang::tok::r_paren) ? ')' : ']')) return false;
                open.pop_back();
            } else if (token.isOneOf(clang::tok::l_brace, clang::tok::r_brace, clang::tok::semi, clang::tok::hash)) {
                return false;
            }
        }
        return open.empty();
    }

    llvm::StringRef root;
    std::vector<MacroFound> &found;
};

// Notes which evaluation lines expand `INT<n>_C` or `UINT<n>_C`, the C library's way to write a constant of a fixed
// width, whose own type, `long` or `long long`, says nothing about the width meant.
// Notes too, as `USE_DEPENDENT`, which lines expand a macro whose value is that of the place it is used at.
class FixedWidths final : public clang::PPCallbacks {
public:
    FixedWidths(const clang::SourceManager &sources, std::vector<uint32_t> &bits) : sources(sources), bits(bits) {}

    void MacroExpands(
        const clang::Token &name, const clang::MacroDefinition &, clang::SourceRange, const clang::MacroArgs *
    ) override {
        llvm::StringRef text = name.getIdentifierInfo()->getName();
        uint32_t width = 0;
        if (text == "__FILE__" || text == "__FILE_NAME__" || text == "__BASE_FILE__" || text == "__LINE__" ||
            text == "__COUNTER__" || text == "__INCLUDE_LEVEL__" || text == "__DATE__" || text == "__TIME__" ||
            text == "__TIMESTAMP__") {
            width = USE_DEPENDENT;
        } else {
            text.consume_front("U");
            if (!text.consume_front("INT") || text.consumeInteger(10, width) || text != "_C") return;
        }
        auto location = sources.getExpansionLoc(name.getLocation());
        if (!sources.isWrittenInMainFile(location)) return;
        auto line = sources.getExpansionLineNumber(location);
        if (line >= VALUES_LINE && line - VALUES_LINE < bits.size()) {
            bits[line - VALUES_LINE] = std::max(bits[line - VALUES_LINE], width);
        }
    }

private:
    const clang::SourceManager &sources;
    std::vector<uint32_t> &bits;
};

class Reader final : public clang::ASTConsumer {
public:
    Reader(Header &header, llvm::StringRef root, const std::vector<MacroFound> &found, std::vector<uint32_t> &fixed)
        : header(header), root(root), found(found), fixed(fixed) {}

    void HandleTranslationUnit(clang::ASTContext &unit) override {
        context = &unit;
        std::vector<const clang::VarDecl *> values(found.size(), nullptr);
        bool is_whole = false;
        for (const clang::Decl *declaration : unit.getTranslationUnitDecl()->decls()) {
            if (const auto *variable = llvm::dyn_cast<clang::VarDecl>(declaration)) {
                llvm::StringRef name = variable->getName();
                size_t index = 0;
                if (name.consume_front(VALUE_PREFIX) && !name.getAsInteger(10, index) && index < values.size()) {
                    values[index] = variable;
                    continue;
                }
            }
            const auto *named = llvm::dyn_cast<clang::NamedDecl>(declaration);
            is_whole |= named && named->getIdentifier() && named->getName() == HEADER_END;
            // Clang declares a builtin by itself where a body first calls it, and no library exports that.
            if (!declaration->isImplicit() && is_bound(declaration->getLocation())) declaration_read(*declaration);
        }
        if (!is_whole && header.findings.empty()) {
            header.findings.push_back({header.text_add("the header ends inside a declaration"), NONE, 0});
        }
        for (size_t index = 0; index < found.size(); index++) macro_read(found[index], values[index], fixed[index]);
        // Reading a record's fields finds further records, which join the end of the same table.
        for (size_t index = 0; index < record_declarations.size(); index++) record_read(index);
    }

private:
    bool is_bound(clang::SourceLocation location) {
        uint32_t offset = 0;
        return is_under(path_of(context->getSourceManager(), location, offset), root);
    }

    Symbol symbol_of(llvm::StringRef name, clang::SourceLocation location) {
        uint32_t offset = 0;
        auto path = path_of(context->getSourceManager(), location, offset);
        return {
            header.text_add(name), path.empty() ? NONE : header.file_find(path), offset,
            order_of(context->getSourceManager(), location), is_under(path, root)
        };
    }

    Text link_name_of(const clang::Decl &declaration, Text name) {
        const auto *label = declaration.getAttr<clang::AsmLabelAttr>();
        return label ? header.text_add(label->getLabel()) : name;
    }

    void declaration_read(const clang::Decl &declaration) {
        if (const auto *function = llvm::dyn_cast<clang::FunctionDecl>(&declaration)) {
            if (functions_seen.insert(function->getName()).second) function_read(*function);
        } else if (const auto *variable = llvm::dyn_cast<clang::VarDecl>(&declaration)) {
            if (!functions_seen.insert(variable->getName()).second) return;
            Function row{};
            row.symbol = symbol_of(variable->getName(), variable->getLocation());
            row.link_name = link_name_of(*variable, row.symbol.name);
            row.type = type_read(variable->getType());
            row.is_variable = 1;
            row.is_local = !variable->hasExternalFormalLinkage();
            row.is_constant = variable->getType().isConstant(*context) && !variable->getType().isVolatileQualified();
            header.functions.push_back(row);
        } else if (const auto *alias = llvm::dyn_cast<clang::TypedefNameDecl>(&declaration)) {
            alias_find(*alias);
        } else if (const auto *record = llvm::dyn_cast<clang::RecordDecl>(&declaration)) {
            record_find(*record);
        } else if (const auto *enumeration = llvm::dyn_cast<clang::EnumDecl>(&declaration)) {
            enum_find(*enumeration);
        }
    }

    // The last declaration has the type every one before it adds to; a parameter's name is the first one given.
    void function_read(const clang::FunctionDecl &declaration) {
        const clang::FunctionDecl &function = *declaration.getMostRecentDecl();
        Function row{};
        row.symbol = symbol_of(declaration.getName(), declaration.getLocation());
        row.link_name = link_name_of(function, row.symbol.name);
        row.type = type_read(function.getType());
        row.parameters_start = static_cast<uint32_t>(header.parameters.size());
        row.parameters_count = function.getNumParams();
        std::vector<llvm::StringRef> names(function.getNumParams());
        bool is_inline = false;
        for (const auto *each : function.redecls()) {
            is_inline |= each->isInlineSpecified();
            for (size_t index = 0; index < std::min<size_t>(names.size(), each->getNumParams()); index++) {
                if (names[index].empty()) names[index] = each->getParamDecl(index)->getName();
            }
        }
        for (llvm::StringRef name : names) header.parameters.push_back({header.text_add(name)});
        row.is_local = !function.hasExternalFormalLinkage() || function.isDefined() || is_inline;
        if (row.is_local && !function.isVariadic()) row.wrapper = header.text_add(wrapper_write(function));
        header.functions.push_back(row);
    }

    // `<result> nya_inline_<name>(<parameters>) { return (<name>)(<parameters>); }`, each type in C's own declarator
    // form, and the name in parentheses so that no function-like macro of it is meant.
    std::string wrapper_write(const clang::FunctionDecl &function) {
        clang::PrintingPolicy policy(context->getLangOpts());
        policy.Bool = false;
        std::string parameters, arguments;
        for (const auto *parameter : function.parameters()) {
            std::string declared = "a" + std::to_string(parameter->getFunctionScopeIndex());
            if (!arguments.empty()) {
                parameters += ", ";
                arguments += ", ";
            }
            arguments += declared;
            parameter->getType().getUnqualifiedType().getAsStringInternal(declared, policy);
            parameters += declared;
        }
        std::string text = WRAPPER_PREFIX.str() + function.getName().str();
        text += "(" + (parameters.empty() ? "void" : parameters) + ")";
        function.getReturnType().getUnqualifiedType().getAsStringInternal(text, policy);
        text += function.getReturnType()->isVoidType() ? " { " : " { return ";
        return text + "(" + function.getName().str() + ")(" + arguments + "); }";
    }

    void macro_read(const MacroFound &macro, const clang::VarDecl *variable, uint32_t fixed_bits) {
        Macro row{};
        row.symbol = {header.text_add(macro.name), header.file_find(macro.file), macro.offset, macro.order, 1};
        row.kind = macro.is_function_like ? MACRO_FUNCTION_LIKE : MACRO_UNEVALUATED;
        row.type = NONE;
        row.fixed_bits = fixed_bits == USE_DEPENDENT ? 0 : fixed_bits;
        const clang::Expr *value = variable && !variable->isInvalidDecl() ? variable->getInit() : nullptr;
        clang::Expr::EvalResult result;
        if (fixed_bits == USE_DEPENDENT || !value || value->containsErrors() || value->isValueDependent()) {
            // Clang does not evaluate it, or gives this place's value and not the program's.
        } else if (const auto *literal = llvm::dyn_cast<clang::StringLiteral>(value->IgnoreParenImpCasts())) {
            row.kind = MACRO_FORMLESS;
            if (literal->getCharByteWidth() == 1) {
                row.kind = MACRO_STRING;
                row.text = header.text_add(literal->getBytes());
            }
        } else if (value->EvaluateAsRValue(result, *context) && !result.HasSideEffects) {
            // The address of a declaration is the linker's to know, not a constant.
            if (!result.Val.isLValue() || !result.Val.getLValueBase()) row.kind = MACRO_FORMLESS;
            if (result.Val.isInt() && result.Val.getInt().getBitWidth() <= 64) {
                row.kind = MACRO_INTEGER;
                const auto &value = result.Val.getInt();
                row.bits = value.isUnsigned() ? value.getZExtValue() : static_cast<uint64_t>(value.getSExtValue());
                row.type = type_read(variable->getType());
            } else if (result.Val.isFloat() && result.Val.getFloat().isFinite()) {
                llvm::APFloat number = result.Val.getFloat();
                bool is_inexact = false;
                number.convert(llvm::APFloat::IEEEdouble(), llvm::APFloat::rmNearestTiesToEven, &is_inexact);
                if (!is_inexact) {
                    row.kind = MACRO_FLOAT;
                    row.bits = number.bitcastToAPInt().getZExtValue();
                    row.type = type_read(variable->getType());
                }
            }
        }
        header.macros.push_back(row);
    }

    uint32_t alias_find(const clang::TypedefNameDecl &declaration) {
        const auto *first = declaration.getCanonicalDecl();
        auto known = alias_rows.find(first);
        if (known != alias_rows.end()) return known->second;
        auto row = static_cast<uint32_t>(header.aliases.size());
        alias_rows[first] = row;
        header.aliases.push_back({symbol_of(declaration.getName(), declaration.getLocation()), NONE, 0});
        uint32_t type = type_read(declaration.getUnderlyingType());
        header.aliases[row].type = type;
        clang::QualType underlying = declaration.getUnderlyingType();
        unsigned align = declaration.getMaxAlignment();
        if (align != 0 && !underlying->isIncompleteType() && !underlying->isFunctionType()) {
            unsigned natural = context->getTypeAlign(underlying.getCanonicalType());
            header.aliases[row].alignment = align < natural   ? ALIAS_ALIGNED_LESS
                                            : align > natural ? ALIAS_ALIGNED_MORE
                                                              : ALIAS_ALIGNED;
        }
        return row;
    }

    // The tag's name, or the typedef's that names a tag without one.
    static llvm::StringRef tag_name(const clang::TagDecl &tag) {
        if (!tag.getName().empty()) return tag.getName();
        const auto *alias = tag.getTypedefNameForAnonDecl();
        return alias ? alias->getName() : llvm::StringRef();
    }

    uint32_t record_find(const clang::RecordDecl &declaration) {
        const auto *first = llvm::cast<clang::RecordDecl>(declaration.getCanonicalDecl());
        auto known = record_rows.find(first);
        if (known != record_rows.end()) return known->second;
        auto row = static_cast<uint32_t>(header.records.size());
        record_rows[first] = row;
        const auto *complete = declaration.getDefinition();
        Record record{};
        const clang::RecordDecl &placed = complete ? *complete : declaration;
        record.symbol = symbol_of(tag_name(placed), placed.getLocation());
        record.is_union = declaration.isUnion();
        record.is_transparent = placed.hasAttr<clang::TransparentUnionAttr>();
        record.is_anonymous = record.symbol.name.length == 0;
        header.records.push_back(record);
        record_declarations.push_back(complete);
        return row;
    }

    void record_read(size_t index) {
        const auto *complete = record_declarations[index];
        if (!complete || complete->isInvalidDecl()) return;
        const auto &layout = context->getASTRecordLayout(complete);
        std::vector<Field> fields;
        bool is_irregular = complete->hasAttr<clang::PackedAttr>() || complete->hasAttr<clang::MSStructAttr>() ||
                            complete->hasAttr<clang::GCCStructAttr>();
        if (const auto *limit = complete->getAttr<clang::MaxFieldAlignmentAttr>()) {
            is_irregular |= limit->getAlignment() < 64;
        }
        for (const auto *field : complete->fields()) {
            Field row{};
            row.name = header.text_add(field->getName());
            row.offset_bits = layout.getFieldOffset(field->getFieldIndex());
            row.type = type_read(field->getType());
            row.bits = field->isBitField() ? field->getBitWidthValue() : NONE;
            is_irregular |= field->isZeroLengthBitField() || field->hasAttr<clang::PackedAttr>() ||
                            (field->isBitField() && field->hasAttr<clang::AlignedAttr>());
            auto extent = context->getTypeInfoInChars(field->getType().getCanonicalType());
            row.size_bytes = extent.Width.getQuantity();
            uint64_t asked = std::max(field->getMaxAlignment(), context->getTypeAlign(field->getType())) / 8;
            row.type_align_bytes = static_cast<uint32_t>(std::min<uint64_t>(extent.Align.getQuantity(), UINT32_MAX));
            row.align_bytes = static_cast<uint32_t>(std::min<uint64_t>(asked, UINT32_MAX));
            row.align_bytes = std::max(row.align_bytes, row.type_align_bytes);
            fields.push_back(row);
        }
        // A tag declared inside a record without a field of it is still a declaration of the file.
        for (const auto *inner : complete->decls()) {
            const auto *tag = llvm::dyn_cast<clang::TagDecl>(inner);
            if (!tag) continue;
            if (const auto *enumeration = llvm::dyn_cast<clang::EnumDecl>(tag)) enum_find(*enumeration);
            if (const auto *held = llvm::dyn_cast<clang::RecordDecl>(tag); held && !held->getName().empty()) {
                record_find(*held);
            }
        }
        auto &record = header.records[index];
        record.size_bytes = layout.getSize().getQuantity();
        record.align_bytes = layout.getAlignment().getQuantity();
        record.fields_start = static_cast<uint32_t>(header.fields.size());
        record.fields_count = static_cast<uint32_t>(fields.size());
        record.is_complete = 1;
        record.is_irregular = is_irregular;
        header.fields.insert(header.fields.end(), fields.begin(), fields.end());
    }

    uint32_t enum_find(const clang::EnumDecl &declaration) {
        const auto *first = declaration.getCanonicalDecl();
        auto known = enum_rows.find(first);
        if (known != enum_rows.end()) return known->second;
        auto row = static_cast<uint32_t>(header.enums.size());
        enum_rows[first] = row;
        const auto *complete = declaration.getDefinition();
        const clang::EnumDecl &placed = complete ? *complete : declaration;
        Enum enumeration{};
        enumeration.symbol = symbol_of(tag_name(placed), placed.getLocation());
        enumeration.is_anonymous = enumeration.symbol.name.length == 0;
        enumeration.integer = NONE;
        enumeration.enumerators_start = static_cast<uint32_t>(header.enumerators.size());
        if (complete) {
            for (const auto *enumerator : complete->enumerators()) {
                auto value = enumerator->getInitVal();
                uint64_t bits = value.isUnsigned() ? value.getZExtValue() : static_cast<uint64_t>(value.getSExtValue());
                header.enumerators.push_back({header.text_add(enumerator->getName()), bits});
                enumeration.enumerators_count++;
            }
            enumeration.integer = type_read(complete->getIntegerType());
        }
        header.enums.push_back(enumeration);
        return row;
    }

    uint32_t type_add(clang::QualType key, Type row) {
        header.types.push_back(row);
        auto index = static_cast<uint32_t>(header.types.size() - 1);
        type_rows[key.getAsOpaquePtr()] = index;
        return index;
    }

    static Type type_of(TypeKind kind, uint32_t first = NONE, uint32_t second = 0, uint32_t count = 0) {
        return {kind, 0, 0, first, second, count};
    }

    static TypeKind builtin_kind(clang::BuiltinType::Kind kind) {
        switch (kind) {
        case clang::BuiltinType::Void: return TYPE_VOID;
        case clang::BuiltinType::Bool: return TYPE_BOOL;
        case clang::BuiltinType::Char_S:
        case clang::BuiltinType::Char_U: return TYPE_CHAR;
        case clang::BuiltinType::SChar: return TYPE_SIGNED_CHAR;
        case clang::BuiltinType::UChar: return TYPE_UNSIGNED_CHAR;
        case clang::BuiltinType::Short: return TYPE_SHORT;
        case clang::BuiltinType::UShort: return TYPE_UNSIGNED_SHORT;
        case clang::BuiltinType::Int: return TYPE_INT;
        case clang::BuiltinType::UInt: return TYPE_UNSIGNED_INT;
        case clang::BuiltinType::Long: return TYPE_LONG;
        case clang::BuiltinType::ULong: return TYPE_UNSIGNED_LONG;
        case clang::BuiltinType::LongLong: return TYPE_LONG_LONG;
        case clang::BuiltinType::ULongLong: return TYPE_UNSIGNED_LONG_LONG;
        case clang::BuiltinType::Int128: return TYPE_INT128;
        case clang::BuiltinType::UInt128: return TYPE_UNSIGNED_INT128;
        case clang::BuiltinType::Float16: return TYPE_FLOAT16;
        case clang::BuiltinType::Float: return TYPE_FLOAT;
        case clang::BuiltinType::Double: return TYPE_DOUBLE;
        default: return TYPE_UNSUPPORTED;
        }
    }

    uint32_t type_read(clang::QualType type) {
        auto known = type_rows.find(type.getAsOpaquePtr());
        if (known != type_rows.end()) return known->second;
        Type row = type_convert(type);
        if (type.isConstQualified()) row.flags |= TYPE_CONST;
        if (type.isVolatileQualified()) row.flags |= TYPE_VOLATILE;
        return type_add(type, row);
    }

    Type type_convert(clang::QualType type) {
        const clang::Type *node = type.getTypePtr();
        if (const auto *alias = llvm::dyn_cast<clang::TypedefType>(node)) {
            Type row = type_of(TYPE_ALIAS, alias_find(*alias->getDecl()));
            if (header.aliases[row.first].alignment == ALIAS_ALIGNED_LESS) row.flags |= TYPE_UNDERALIGNED;
            return row;
        }
        if (const auto *builtin = llvm::dyn_cast<clang::BuiltinType>(node)) {
            auto kind = builtin_kind(builtin->getKind());
            if (kind != TYPE_UNSUPPORTED) return type_of(kind);
        } else if (const auto *pointer = llvm::dyn_cast<clang::PointerType>(node)) {
            return type_of(TYPE_POINTER, type_read(pointer->getPointeeType()));
        } else if (const auto *array = llvm::dyn_cast<clang::ConstantArrayType>(node)) {
            if (array->getSize().getActiveBits() <= 32) {
                auto count = static_cast<uint32_t>(array->getSize().getZExtValue());
                return type_of(TYPE_ARRAY, type_read(array->getElementType()), 0, count);
            }
        } else if (const auto *flexible = llvm::dyn_cast<clang::IncompleteArrayType>(node)) {
            return type_of(TYPE_FLEXIBLE_ARRAY, type_read(flexible->getElementType()));
        } else if (const auto *vector = llvm::dyn_cast<clang::VectorType>(node)) {
            return type_of(TYPE_VECTOR, type_read(vector->getElementType()), 0, vector->getNumElements());
        } else if (const auto *record = llvm::dyn_cast<clang::RecordType>(node)) {
            return type_of(TYPE_RECORD, record_find(*record->getDecl()));
        } else if (const auto *enumeration = llvm::dyn_cast<clang::EnumType>(node)) {
            return type_of(TYPE_ENUM, enum_find(*enumeration->getDecl()));
        } else if (const auto *function = llvm::dyn_cast<clang::FunctionType>(node)) {
            return function_convert(*function);
        } else {
            auto next = type.getSingleStepDesugaredType(*context);
            if (next != type) {
                Type row = header.types[type_read(next)];
                // `size_t` and `ptrdiff_t` as clang itself writes them, `sizeof`'s type among them.
                if (llvm::isa<clang::PredefinedSugarType>(node)) {
                    row.kind = next->isSignedIntegerType() ? TYPE_LONG_LONG : TYPE_UNSIGNED_LONG_LONG;
                }
                return row;
            }
        }
        auto name = header.text_add(type.getAsString());
        return type_of(TYPE_UNSUPPORTED, name.start, name.length);
    }

    Type function_convert(const clang::FunctionType &function) {
        std::vector<uint32_t> parameters;
        uint32_t result = type_read(function.getReturnType());
        const auto *prototype = llvm::dyn_cast<clang::FunctionProtoType>(&function);
        if (prototype) {
            for (auto parameter : prototype->param_types()) parameters.push_back(type_read(parameter));
        }
        auto start = static_cast<uint32_t>(header.type_lists.size());
        header.type_lists.insert(header.type_lists.end(), parameters.begin(), parameters.end());
        Type row = type_of(TYPE_FUNCTION, result, start, static_cast<uint32_t>(parameters.size()));
        if (!prototype) row.flags |= TYPE_UNPROTOTYPED;
        if (prototype && prototype->isVariadic()) row.flags |= TYPE_VARIADIC;
        if (function.getCallConv() != clang::CC_C) row.flags |= TYPE_FOREIGN_CONVENTION;
        return row;
    }

    Header &header;
    llvm::StringRef root;
    const std::vector<MacroFound> &found;
    std::vector<uint32_t> &fixed;
    clang::ASTContext *context = nullptr;
    llvm::StringSet<> functions_seen;
    llvm::DenseMap<const void *, uint32_t> type_rows, record_rows, enum_rows, alias_rows;
    std::vector<const clang::RecordDecl *> record_declarations;
};

class ReadAction final : public clang::ASTFrontendAction {
public:
    ReadAction(Header &header, llvm::StringRef root, const std::vector<MacroFound> &found)
        : header(header), root(root), found(found), fixed(found.size(), 0) {}

    std::unique_ptr<clang::ASTConsumer> CreateASTConsumer(clang::CompilerInstance &compiler, llvm::StringRef) override {
        compiler.getPreprocessor().addPPCallbacks(std::make_unique<FixedWidths>(compiler.getSourceManager(), fixed));
        return std::make_unique<Reader>(header, root, found, fixed);
    }

private:
    Header &header;
    llvm::StringRef root;
    const std::vector<MacroFound> &found;
    std::vector<uint32_t> fixed;
};

// Runs `action` over the main file `main`, clang's errors joining the header's findings.
bool action_run(const Request &request, Header &header, std::string main, clang::FrontendAction &action) {
    auto files = llvm::makeIntrusiveRefCnt<CallerFileSystem>(request.files, std::move(main));
    Findings findings(header);
    clang::DiagnosticOptions options;
    auto diagnostics = clang::CompilerInstance::createDiagnostics(*files, options, &findings, false);
    auto invocation = std::make_shared<clang::CompilerInvocation>();
    if (!clang::CompilerInvocation::CreateFromArgs(*invocation, request.arguments, *diagnostics)) return false;
    clang::CompilerInstance compiler(std::move(invocation));
    compiler.setVirtualFileSystem(files);
    compiler.createDiagnostics(&findings, false);
    return compiler.ExecuteAction(action);
}

void header_read(const Request &request, Header &header) {
    std::string include = "#include \"" + request.header.str() + "\"\n";
    std::vector<MacroFound> found;
    MacrosAction macros(request.root, found);
    action_run(request, header, include, macros);
    // The parse gives every error again, in its own order among those only a parse finds.
    header = Header();
    if (macros.too_deep) {
        auto message = "a declarator holds more than " + std::to_string(DECLARATOR_DEPTH_MAX) + " `*` and `[`";
        header.findings.push_back({header.text_add(message), header.file_find(macros.too_deep->first),
                                   macros.too_deep->second});
        return;
    }
    std::string main = include + "typedef int " + HEADER_END.str() + ";\n";
    for (size_t index = 0; index < found.size(); index++) {
        if (found[index].is_evaluated) {
            main += "__auto_type " + VALUE_PREFIX.str() + std::to_string(index) + " = (" + found[index].name + ");";
        }
        main += '\n';
    }
    // The longer main file puts every header that much later, and the macros keep their places among declarations.
    for (auto &macro : found) macro.order += static_cast<uint32_t>(main.size() - include.size());
    ReadAction read(header, request.root, found);
    action_run(request, header, std::move(main), read);
}

template <typename Row> Slice slice_of(const std::vector<Row> &rows) { return {rows.data(), rows.size()}; }

} // namespace

extern "C" {

struct NyaText {
    const char *start;
    size_t length;
};

/// Reads `header` for the target `arguments` name, `clang -cc1`'s own, asking `ask` for every file, and fills `tables`
/// with slices that live until `nya_clang_header_free` takes the returned handle.
void *nya_clang_header_read(
    NyaText header, NyaText root, const char *const *arguments, size_t argument_count, FileAsk ask, void *context,
    Tables *tables
) {
    Request request{
        llvm::StringRef(header.start, header.length),
        llvm::StringRef(root.start, root.length),
        std::vector<const char *>(arguments, arguments + argument_count),
        {ask, context},
    };
    request.arguments.push_back(MAIN_PATH.data());
    auto *read = new Header();
    header_read(request, *read);
    *tables = {
        {read->text.data(), read->text.size()}, slice_of(read->files), slice_of(read->types),
        slice_of(read->type_lists), slice_of(read->records), slice_of(read->fields), slice_of(read->enums),
        slice_of(read->enumerators), slice_of(read->aliases), slice_of(read->functions), slice_of(read->parameters),
        slice_of(read->macros), slice_of(read->findings),
    };
    return read;
}

void nya_clang_header_free(void *header) { delete static_cast<Header *>(header); }
}
