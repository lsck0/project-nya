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
#include "clang/AST/Mangle.h"
#include "clang/AST/RecordLayout.h"
#include "clang/AST/RecursiveASTVisitor.h"
#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "clang/Frontend/FrontendActions.h"
#include "clang/Lex/MacroArgs.h"
#include "clang/Lex/MacroInfo.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/ADT/StringSet.h"
#include "llvm/Support/ErrorHandling.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/VirtualFileSystem.h"

namespace {

// ------------------------------------------------------------------------------------------------------------ tables

// The rows `clang.rs` declares, which `build.rs` writes in C++.
#include "tables.h"

// `Alias::alignment`: how far its own attribute aligns it from its type.
enum AliasAlignment : uint32_t { ALIAS_ALIGNED, ALIAS_ALIGNED_LESS, ALIAS_ALIGNED_MORE };

static_assert(sizeof(Symbol) == 24 && sizeof(Type) == 16 && sizeof(Field) == 40 && sizeof(Record) == 56);
static_assert(sizeof(Enumerator) == 16 && sizeof(Enum) == 40 && sizeof(Alias) == 32);
static_assert(sizeof(Function) == 60 && sizeof(Macro) == 56 && sizeof(Finding) == 16);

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
    std::vector<Text> parameters;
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
constexpr llvm::StringLiteral PARAMETER_PREFIX = "nya_a";

class CallerFile final : public llvm::vfs::File {
public:
    CallerFile(llvm::vfs::Status status, llvm::StringRef bytes) : known(std::move(status)), bytes(bytes) {}

    llvm::ErrorOr<llvm::vfs::Status> status() override { return known; }
    llvm::ErrorOr<std::unique_ptr<llvm::MemoryBuffer>> getBuffer(const llvm::Twine &name, int64_t, bool, bool) override {
        auto copy = llvm::MemoryBuffer::getMemBufferCopy(bytes, name);
        // Null where the machine refuses it, and clang reads it unasked.
        if (!copy) llvm::report_bad_alloc_error("no memory for the copy of a header");
        return copy;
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

struct HeaderRequest {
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
    // `Integer` for one that the parse evaluates, which says what it is.
    MacroKind kind;
    // Why an `Oversized` one is.
    std::string excess;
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

// Counts what clang makes as it expands macros, those of each step and of each argument among them: the tokens, and the
// text that `#` and `##` spell, which no token count bounds. Past a limit it cuts what is open short. Clang tells of a
// macro's use before it builds what it expands to, and holds that and each expanded argument whole, so the size of both
// is known here first. One meter counts for a whole header, since clang keeps what it made until the end.
class ExpansionMeter final : public clang::PPCallbacks {
public:
    explicit ExpansionMeter(clang::Preprocessor &preprocessor) : preprocessor(preprocessor) {}

    // Limits what follows to the size of one macro.
    void macro_begin() {
        excess.clear();
        tokens_end = tokens + MACRO_SIZE_MAX;
        text_end = text + MACRO_SIZE_MAX;
        limits_check();
    }

    // Gives back the macros and the `##` a cut took.
    void macro_end() {
        for (auto *token : unjoined) token->setKind(clang::tok::hashhash);
        unjoined.clear();
        for (auto *identifier : undefined) identifier->setHasMacroDefinition(true);
        undefined.clear();
    }

    bool is_over() const { return !excess.empty(); }

    void MacroExpands(
        const clang::Token &name, const clang::MacroDefinition &definition, clang::SourceRange,
        const clang::MacroArgs *used
    ) override {
        auto *macro = definition.getMacroInfo();
        if (!macro) return;
        auto *arguments = const_cast<clang::MacroArgs *>(used);
        if (!is_over() && depth == CALL_DEPTH_MAX) {
            excess = "the calls of macros here nest more than " + std::to_string(CALL_DEPTH_MAX) + " deep";
        }
        // Expanding an argument comes back here for each call in it.
        depth++;
        if (!is_over()) expansion_count(*macro, arguments);
        depth--;
        if (!is_over()) return;
        if (!crossed) crossed = name.getLocation();
        // What the header lacks from here on is no mistake of its own.
        preprocessor.getDiagnostics().setSuppressAllDiagnostics(true);
        arguments_empty(arguments);
        // Clang still builds this one's body, and writes the text so far anew at each `##` of a row.
        for (const auto &token : macro->tokens()) {
            if (token.isNot(clang::tok::hashhash)) continue;
            unjoined.push_back(const_cast<clang::Token *>(&token));
            unjoined.back()->setKind(clang::tok::unknown);
        }
        // Every macro goes at the first cut, and one defined after it at its first use.
        if (undefined.empty()) {
            for (const auto &entry : preprocessor.macros()) undefine(const_cast<clang::IdentifierInfo *>(entry.first));
        }
        undefine(name.getIdentifierInfo());
    }

    // The use that passed the limit first.
    std::optional<clang::SourceLocation> crossed;
    // What was counted and the limit it passed.
    std::string excess;

private:
    void limits_check() {
        if (is_over()) return;
        auto told = [&](llvm::StringRef subject, const char *verb, uint64_t limit, const char *counted) {
            excess = (subject + verb + " more than " + llvm::Twine(limit) + counted).str();
        };
        llvm::StringRef header = "the macros up to here ";
        if (tokens > HEADER_TOKENS_MAX) return told(header, "take", HEADER_TOKENS_MAX, " tokens to expand");
        if (text > HEADER_TEXT_MAX) return told(header, "spell", HEADER_TEXT_MAX, " bytes of text by `#` and `##`");
        if (tokens > tokens_end) return told("it ", "takes", MACRO_SIZE_MAX, " tokens to expand");
        if (text > text_end) told("it ", "spells", MACRO_SIZE_MAX, " bytes of text by `#` and `##`");
    }

    // Follows `TokenLexer::ExpandFunctionArguments`: an argument beside `#` or `##` stands as it was written, any other
    // one expanded, and a `__VA_OPT__( ... )` holds nothing in a call without variadic arguments.
    void expansion_count(const clang::MacroInfo &macro, clang::MacroArgs *arguments) {
        using namespace clang::tok;
        // Clang holds each argument as it was written, however deep the calls in it nest.
        for (unsigned index = 0; arguments && index < arguments->getNumMacroArguments(); index++) {
            tokens += arguments->getArgLength(arguments->getUnexpArgument(index));
        }
        limits_check();
        // `__FILE__` and its like spell a path.
        if (macro.isBuiltinMacro()) text += BUILTIN_TEXT;
        auto body = macro.tokens();
        auto is_at = [&](size_t index, TokenKind kind) { return index < body.size() && body[index].is(kind); };
        // The bytes of the last token so far, which the next `##` writes anew with the first one behind it, or 0 where
        // nothing stands before that and clang drops the `##`.
        uint64_t last = 0;
        bool is_joined = false;
        // The parentheses open in a `__VA_OPT__( ... )`, and the bytes of the string a `#` before it makes of it.
        unsigned group_depth = 0;
        std::optional<uint64_t> group_string;
        for (size_t index = 0; index < body.size() && !is_over(); index++) {
            const auto &token = body[index];
            const auto *name = token.getIdentifierInfo();
            if (macro.isVariadic() && name && name->isStr("__VA_OPT__") && is_at(index + 1, l_paren)) {
                if (!is_joined) last = 0;
                if (index > 0 && body[index - 1].isOneOf(hash, hashat)) group_string = last;
                group_depth = 1;
                index++;
                continue;
            }
            if (group_depth > 0) {
                group_depth += token.is(l_paren);
                group_depth -= token.is(r_paren);
                if (group_depth == 0) {
                    if (group_string) text_add(last = *group_string);
                    group_string.reset();
                    is_joined = false;
                    continue;
                }
                // Clang reads each token of a group that it leaves out.
                if (!arguments->invokedWithVariadicArgument(&macro, preprocessor)) {
                    tokens++;
                    limits_check();
                    continue;
                }
            }
            is_joined |= token.is(hashhash);
            if (token.is(hashhash) || (macro.isFunctionLike() && token.isOneOf(hash, hashat))) continue;
            int parameter = arguments ? macro.getParameterNum(name) : -1;
            bool is_quoted = parameter >= 0 && index > 0 && body[index - 1].isOneOf(hash, hashat);
            llvm::ArrayRef<clang::Token> made = token;
            if (parameter >= 0) {
                bool is_written = is_quoted || (index > 0 && is_at(index - 1, hashhash)) || is_at(index + 1, hashhash);
                const auto *written = arguments->getUnexpArgument(parameter);
                made = is_written ? llvm::ArrayRef(written, arguments->getArgLength(written))
                                  : llvm::ArrayRef(arguments->getPreExpArgument(parameter, preprocessor));
                if (!made.empty() && made.back().is(eof)) made = made.drop_back();
                // The `, ##__VA_ARGS__` of GNU C joins nothing.
                bool is_variadic = macro.isVariadic() && parameter + 1 == static_cast<int>(macro.getNumParams());
                if (is_variadic && index > 1 && is_at(index - 2, comma)) is_joined = false;
            }
            tokens += is_quoted ? 1 : made.size();
            uint64_t string = is_quoted ? string_size(made) : 0;
            // A string in a string gets a `\` before each of its own.
            if (group_string) *group_string += is_quoted ? 2 * string : string_size(made);
            if (is_quoted || !made.empty()) {
                uint64_t first = is_quoted ? string : made.front().getLength();
                is_joined &= last > 0;
                if (is_joined) first += last;
                if (is_quoted || is_joined) text_add(first);
                last = is_quoted || made.size() == 1 ? first : made.back().getLength();
            } else if (!is_joined) {
                last = 0;
            }
            is_joined = false;
            limits_check();
        }
    }

    // Counts the result of one `#` or `##`.
    void text_add(uint64_t size) {
        text += size;
        limits_check();
        if (is_over() || size <= SPELLING_SIZE_MAX) return;
        excess = "a `#` or `##` here spells more than " + std::to_string(SPELLING_SIZE_MAX) + " bytes";
    }

    // The bytes of the string `#` makes of the tokens: a `\` before each quote and `\` of a string, and a space between
    // two tokens.
    static uint64_t string_size(llvm::ArrayRef<clang::Token> made) {
        uint64_t size = 2;
        for (const auto &token : made) {
            size += token.getLength() + 1;
            if (!token.isLiteral() || !token.getLiteralData()) continue;
            llvm::StringRef written(token.getLiteralData(), token.getLength());
            size += written.count('"') + written.count('\\');
        }
        return size;
    }

    void arguments_empty(clang::MacroArgs *arguments) {
        unsigned count = arguments ? arguments->getNumMacroArguments() : 0;
        for (unsigned index = count; index-- > 0;) {
            auto *written = const_cast<clang::Token *>(arguments->getUnexpArgument(index));
            for (; written->isNot(clang::tok::eof); written++) written->setKind(clang::tok::eof);
        }
        for (unsigned index = 0; index < count; index++) {
            auto &expanded = const_cast<std::vector<clang::Token> &>(arguments->getPreExpArgument(index, preprocessor));
            expanded.erase(expanded.begin(), expanded.end() - 1);
        }
    }

    void undefine(clang::IdentifierInfo *identifier) {
        if (!identifier->hasMacroDefinition()) return;
        identifier->setHasMacroDefinition(false);
        undefined.push_back(identifier);
    }

    static constexpr uint64_t BUILTIN_TEXT = 256;
    // Clang goes down its stack for each call in an argument of another.
    static constexpr unsigned CALL_DEPTH_MAX = 1000;

    clang::Preprocessor &preprocessor;
    std::vector<clang::IdentifierInfo *> undefined;
    std::vector<clang::Token *> unjoined;
    uint64_t tokens = 0;
    uint64_t text = 0;
    uint64_t tokens_end = HEADER_TOKENS_MAX;
    uint64_t text_end = HEADER_TEXT_MAX;
    unsigned depth = 0;
};

class MacrosAction final : public clang::PreprocessOnlyAction {
public:
    MacrosAction(llvm::StringRef root, std::vector<MacroFound> &found) : root(root), found(found) {}

    // What clang itself would not end at: a declarator past `DECLARATOR_DEPTH_MAX`, macros past a limit of the meter,
    // or a `::` where an expression or a type starts, which clang 23.1.7 looks for a C++ scope behind for good.
    struct Refusal {
        std::string message;
        std::string path;
        uint32_t offset;
    };
    std::optional<Refusal> refusal;

    void ExecuteAction() override {
        auto &preprocessor = getCompilerInstance().getPreprocessor();
        bool is_header_read = false;
        auto token_watch = [&, depth = 0u, is_start = false](const clang::Token &token) mutable {
            using namespace clang::tok;
            if (is_header_read || refusal) return;
            if (token.is(coloncolon) && is_start) refuse(token.getLocation(), "C has no `::` before a name");
            is_start = token.is(l_paren) || (token.getIdentifierInfo() && !token.is(identifier));
            if (token.isOneOf(semi, comma, l_brace, r_brace)) depth = 0;
            if (token.isOneOf(star, l_square) && ++depth > DECLARATOR_DEPTH_MAX) {
                auto limit = std::to_string(DECLARATOR_DEPTH_MAX);
                refuse(token.getLocation(), "a declarator holds more than " + limit + " `*` and `[`");
            }
        };
        preprocessor.setTokenWatcher(std::move(token_watch));
        auto owned = std::make_unique<ExpansionMeter>(preprocessor);
        auto &meter = *owned;
        preprocessor.addPPCallbacks(std::move(owned));
        clang::PreprocessOnlyAction::ExecuteAction();
        is_header_read = true;
        // What stands behind the cut says nothing true of the header.
        if (meter.crossed) refuse(*meter.crossed, meter.excess);
        if (refusal) return;
        auto &sources = preprocessor.getSourceManager();
        // Expanding one may define another.
        std::vector<std::pair<clang::IdentifierInfo *, const clang::MacroInfo *>> defined;
        for (const auto &entry : preprocessor.macros()) {
            auto *name = const_cast<clang::IdentifierInfo *>(entry.first);
            if (const auto *information = preprocessor.getMacroInfo(name)) defined.emplace_back(name, information);
        }
        // The first ones of the header take what all share, where clang's own table is in the order of addresses.
        auto order = [&](const auto &macro) { return order_of(sources, macro.second->getDefinitionLoc()); };
        std::sort(defined.begin(), defined.end(), [&](const auto &left, const auto &right) {
            return order(left) < order(right);
        });
        for (const auto &[name, information] : defined) {
            uint32_t offset = 0;
            auto path = path_of(sources, information->getDefinitionLoc(), offset);
            // A macro without a value, an include guard among them, is no constant.
            bool is_function_like = information->isFunctionLike();
            if (!is_under(path, root) || (!is_function_like && information->tokens_empty())) continue;
            auto location = information->getDefinitionLoc();
            auto kind = is_function_like ? MacroKind::FunctionLike : macro_weigh(preprocessor, meter, name, location);
            auto excess = kind == MacroKind::Oversized ? meter.excess : std::string();
            found.push_back({name->getName().str(), path, offset, order_of(sources, location), kind, excess});
        }
    }

private:
    void refuse(clang::SourceLocation location, std::string message) {
        uint32_t offset = 0;
        auto path = path_of(getCompilerInstance().getSourceManager(), location, offset);
        refusal = Refusal{std::move(message), std::move(path), offset};
    }

    // Whether what a macro expands to can stand in the parentheses of its evaluation line: it is of a size clang holds,
    // leaves the closing one alone, so that it takes none of the lines behind it along, and holds no `::`.
    static MacroKind macro_weigh(
        clang::Preprocessor &preprocessor, ExpansionMeter &meter, clang::IdentifierInfo *name,
        clang::SourceLocation location
    ) {
        using namespace clang::tok;
        meter.macro_begin();
        if (meter.is_over()) return MacroKind::Oversized;
        clang::Token line[3];
        for (auto &token : line) {
            token.startToken();
            token.setLocation(location);
        }
        line[0].setKind(identifier);
        line[0].setIdentifierInfo(name);
        line[1].setKind(r_paren);
        line[2].setKind(eof);
        preprocessor.EnterTokenStream(line, false, false);
        std::string open = ")";
        bool is_whole = true;
        clang::Token token;
        for (preprocessor.Lex(token); token.isNot(eof); preprocessor.Lex(token)) {
            is_whole &= !open.empty();
            if (token.isOneOf(l_paren, l_square)) {
                open.push_back(token.is(l_paren) ? ')' : ']');
            } else if (token.isOneOf(r_paren, r_square)) {
                is_whole = is_whole && open.back() == (token.is(r_paren) ? ')' : ']');
                if (!open.empty()) open.pop_back();
            } else if (token.isOneOf(l_brace, r_brace, semi, hash, coloncolon)) {
                is_whole = false;
            }
        }
        preprocessor.RemoveTopOfLexerStack();
        meter.macro_end();
        if (meter.is_over()) return MacroKind::Oversized;
        return is_whole && open.empty() ? MacroKind::Integer : MacroKind::Unevaluated;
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

// What a type holds, up to its typedefs, that its own text cannot say in another declaration: a tag without a name or
// seen in one function alone, and a `typeof`, whose expression may name a parameter.
class UnwritableFinder : public clang::RecursiveASTVisitor<UnwritableFinder> {
public:
    bool VisitTagType(clang::TagType *type) {
        const clang::TagDecl *tag = type->getDecl();
        bool is_named = !tag->getName().empty() || tag->getTypedefNameForAnonDecl();
        has_unnamed |= !is_named || !tag->getDeclContext()->getRedeclContext()->isFileContext();
        return true;
    }
    bool VisitTypeOfExprType(clang::TypeOfExprType *) { return has_typeof = true; }
    bool VisitTypeOfType(clang::TypeOfType *) { return has_typeof = true; }

    bool has_unnamed = false;
    bool has_typeof = false;
};

// Whether an expression holds literals and operators alone: no cast, `sizeof`, name or call, whose types C declares.
class LiteralsOnly : public clang::RecursiveASTVisitor<LiteralsOnly> {
public:
    bool VisitStmt(clang::Stmt *part) {
        return llvm::isa<
            clang::IntegerLiteral, clang::FloatingLiteral, clang::CharacterLiteral, clang::ParenExpr,
            clang::ImplicitCastExpr, clang::UnaryOperator, clang::BinaryOperator, clang::ConditionalOperator>(part);
    }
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
        if (const auto *label = declaration.getAttr<clang::AsmLabelAttr>()) return header.text_add(label->getLabel());
        // C mangles the name of an overloaded function as C++ does.
        if (declaration.hasAttr<clang::OverloadableAttr>()) {
            return header.text_add(clang::ASTNameGenerator(*context).getName(&declaration));
        }
        return name;
    }

    void declaration_read(const clang::Decl &declaration) {
        if (const auto *function = llvm::dyn_cast<clang::FunctionDecl>(&declaration)) {
            if (!functions_seen.insert(function->getCanonicalDecl()).second) return;
            bool is_overload = !names_seen.insert(function->getName()).second;
            function_read(*function, is_overload);
        } else if (const auto *variable = llvm::dyn_cast<clang::VarDecl>(&declaration)) {
            if (!names_seen.insert(variable->getName()).second) return;
            Function row{};
            row.symbol = symbol_of(variable->getName(), variable->getLocation());
            row.link_name = link_name_of(*variable, row.symbol.name);
            row.type_id = type_read(variable->getType());
            row.is_variable = true;
            row.is_local = !variable->hasExternalFormalLinkage();
            row.is_constant = variable->getType().isConstant(*context) && !variable->getType().isVolatileQualified();
            if (variable->getTLSKind() != clang::VarDecl::TLS_None) row.obstacle = Obstacle::ThreadLocal;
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
    void function_read(const clang::FunctionDecl &declaration, bool is_overload) {
        const clang::FunctionDecl &function = *declaration.getMostRecentDecl();
        Function row{};
        row.symbol = symbol_of(declaration.getName(), declaration.getLocation());
        row.link_name = link_name_of(function, row.symbol.name);
        row.type_id = type_read(function.getType());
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
        for (llvm::StringRef name : names) header.parameters.push_back(header.text_add(name));
        row.is_local = !function.hasExternalFormalLinkage() || function.isDefined() || is_inline;
        row.is_noreturn = function.isNoReturn();
        if (is_overload) {
            row.obstacle = Obstacle::Overloaded;
        } else if (row.is_local) {
            row.obstacle = wrapper_obstacle(function);
        }
        if (row.is_local && row.obstacle == Obstacle::None) row.wrapper = header.text_add(wrapper_write(function));
        header.functions.push_back(row);
    }

    Obstacle wrapper_obstacle(const clang::FunctionDecl &function) {
        if (!function.hasExternalFormalLinkage() && !function.isDefined()) return Obstacle::Bodiless;
        if (function.isVariadic()) return Obstacle::InlineVariadic;
        if (is_call_refused(function)) return Obstacle::InlineUncallable;
        UnwritableFinder finder;
        finder.TraverseType(type_writable(function.getType()));
        return finder.has_unnamed ? Obstacle::InlineUnnamed : Obstacle::None;
    }

    // Whether clang refuses a plain call, some only as it generates code: an inlined body may use no feature of the
    // processor its caller has not, and both have to pass a vector alike.
    bool is_call_refused(const clang::FunctionDecl &function) {
        const auto *diagnosed = function.getAttr<clang::ErrorAttr>();
        if (function.isUnavailable() || (diagnosed && diagnosed->isError())) return true;
        // A condition over a parameter, which is no constant in a wrapper, holds for neither attribute.
        auto holds = [&](const auto *attribute) {
            bool is_true = false;
            return attribute->getCond()->EvaluateAsBooleanCondition(is_true, *context) && is_true;
        };
        if (!llvm::all_of(function.specific_attrs<clang::EnableIfAttr>(), holds)) return true;
        for (const auto *attribute : function.specific_attrs<clang::DiagnoseIfAttr>()) {
            if (attribute->getDefaultSeverity() == clang::DiagnoseIfAttr::DS_error && holds(attribute)) return true;
        }
        llvm::StringMap<bool> needed;
        context->getFunctionFeatureMap(needed, &function);
        const auto &present = context->getTargetInfo().getTargetOpts().FeatureMap;
        // x86_64 passes a wide vector in a register that only a caller of the same features has.
        auto is_passed_apart = [&](clang::QualType type) {
            uint64_t width = type->isVectorType() ? context->getTypeSize(type) : 0;
            llvm::StringRef feature = width > 256 ? "avx512f" : "avx";
            return width > 128 && needed.lookup(feature) != present.lookup(feature);
        };
        if (context->getTargetInfo().getTriple().isX86_64() &&
            (is_passed_apart(function.getReturnType()) || llvm::any_of(function.parameters(), [&](const auto *each) {
                 return is_passed_apart(each->getType());
             }))) {
            return true;
        }
        if (!function.hasAttr<clang::AlwaysInlineAttr>()) return false;
        return llvm::any_of(needed, [&](const auto &feature) {
            return feature.second && !present.lookup(feature.first());
        });
    }

    // `<result> nya_inline_<name>(<parameters>) { return (<name>)(<parameters>); }`, each type in C's own declarator
    // form, and the name in parentheses so that no function-like macro of it is meant.
    // A parameter's name is one the binder keeps, since it hides what else has it, a type or the function itself.
    std::string wrapper_write(const clang::FunctionDecl &function) {
        clang::PrintingPolicy policy(context->getLangOpts());
        policy.Bool = false;
        std::string parameters, arguments;
        // A function defined without a prototype takes its arguments promoted, which its type says and `parameters` not.
        llvm::ArrayRef<clang::QualType> types;
        if (const auto *prototype = function.getType()->getAs<clang::FunctionProtoType>()) {
            types = prototype->getParamTypes();
        }
        for (size_t index = 0; index < types.size(); index++) {
            std::string declared = PARAMETER_PREFIX.str() + std::to_string(index);
            if (!arguments.empty()) {
                parameters += ", ";
                arguments += ", ";
            }
            arguments += declared;
            type_writable(types[index]).getAsStringInternal(declared, policy);
            parameters += declared;
        }
        std::string text = WRAPPER_PREFIX.str() + function.getName().str();
        text += "(" + (parameters.empty() ? "void" : parameters) + ")";
        type_writable(function.getReturnType()).getAsStringInternal(text, policy);
        text += function.getReturnType()->isVoidType() ? " { " : " { return ";
        return text + "(" + function.getName().str() + ")(" + arguments + "); }";
    }

    // The type as its declaration writes it, or what it stands for where a `typeof` names what only that one sees.
    static clang::QualType type_writable(clang::QualType type) {
        UnwritableFinder finder;
        finder.TraverseType(type);
        return (finder.has_typeof ? type.getCanonicalType() : type).getUnqualifiedType();
    }

    void macro_read(const MacroFound &macro, const clang::VarDecl *variable, uint32_t fixed_bits) {
        Macro row{};
        row.symbol = {header.text_add(macro.name), header.file_find(macro.file), macro.offset, macro.order, true};
        row.kind = macro.kind == MacroKind::Integer ? MacroKind::Unevaluated : macro.kind;
        row.type_id = NONE;
        row.text = header.text_add(macro.excess);
        row.fixed_bits = fixed_bits == USE_DEPENDENT ? 0 : fixed_bits;
        const clang::Expr *value = variable && !variable->isInvalidDecl() ? variable->getInit() : nullptr;
        clang::Expr::EvalResult result;
        if (fixed_bits == USE_DEPENDENT || !value || value->containsErrors() || value->isValueDependent()) {
            // Clang does not evaluate it, or gives this place's value and not the program's.
        } else if (const auto *literal = llvm::dyn_cast<clang::StringLiteral>(value->IgnoreParenImpCasts())) {
            row.kind = MacroKind::Formless;
            if (literal->getCharByteWidth() == 1) {
                row.kind = MacroKind::String;
                row.text = header.text_add(literal->getBytes());
            }
        } else if (value->EvaluateAsRValue(result, *context) && !result.HasSideEffects) {
            row.is_of_literals_alone = LiteralsOnly().TraverseStmt(const_cast<clang::Expr *>(value));
            // The address of a declaration is the linker's to know, not a constant.
            if (!result.Val.isLValue() || !result.Val.getLValueBase()) row.kind = MacroKind::Formless;
            if (result.Val.isInt() && result.Val.getInt().getBitWidth() <= 64) {
                row.kind = MacroKind::Integer;
                const auto &value = result.Val.getInt();
                row.bits = value.isUnsigned() ? value.getZExtValue() : static_cast<uint64_t>(value.getSExtValue());
                row.type_id = type_read(variable->getType());
            } else if (result.Val.isFloat() && result.Val.getFloat().isFinite()) {
                llvm::APFloat number = result.Val.getFloat();
                bool is_inexact = false;
                number.convert(llvm::APFloat::IEEEdouble(), llvm::APFloat::rmNearestTiesToEven, &is_inexact);
                if (!is_inexact) {
                    row.kind = MacroKind::Float;
                    row.bits = number.bitcastToAPInt().getZExtValue();
                    row.type_id = type_read(variable->getType());
                }
            }
        }
        header.macros.push_back(row);
    }

    uint32_t alias_find(const clang::TypedefNameDecl &declaration) {
        const auto *first = declaration.getCanonicalDecl();
        auto [known, is_new] = alias_rows.try_emplace(first, header.aliases.size());
        uint32_t row = known->second;
        if (!is_new) return row;
        header.aliases.push_back({symbol_of(declaration.getName(), declaration.getLocation()), NONE, 0});
        uint32_t type = type_read(declaration.getUnderlyingType());
        header.aliases[row].type_id = type;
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
        auto [known, is_new] = record_rows.try_emplace(first, header.records.size());
        uint32_t row = known->second;
        if (!is_new) return row;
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
            row.type_id = type_read(field->getType());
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
        record.is_complete = true;
        record.is_irregular = is_irregular;
        header.fields.insert(header.fields.end(), fields.begin(), fields.end());
    }

    uint32_t enum_find(const clang::EnumDecl &declaration) {
        const auto *first = declaration.getCanonicalDecl();
        auto [known, is_new] = enum_rows.try_emplace(first, header.enums.size());
        uint32_t row = known->second;
        if (!is_new) return row;
        const auto *complete = declaration.getDefinition();
        const clang::EnumDecl &placed = complete ? *complete : declaration;
        Enum enumeration{};
        enumeration.symbol = symbol_of(tag_name(placed), placed.getLocation());
        enumeration.is_anonymous = enumeration.symbol.name.length == 0;
        enumeration.enumerators_start = static_cast<uint32_t>(header.enumerators.size());
        if (complete) {
            for (const auto *enumerator : complete->enumerators()) {
                const auto &value = enumerator->getInitVal();
                enumeration.is_wide |= !(value.isUnsigned() ? value.isIntN(64) : value.isSignedIntN(64));
                header.enumerators.push_back(
                    {header.text_add(enumerator->getName()), value.extOrTrunc(64).getZExtValue()}
                );
                enumeration.enumerators_count++;
            }
            // An enum over `_Bool` holds a byte in memory, where the type itself says 1 bit of value.
            enumeration.integer_bits = static_cast<uint32_t>(context->getTypeSize(complete->getIntegerType()));
            enumeration.is_signed = complete->getIntegerType()->isSignedIntegerType();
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
        case clang::BuiltinType::Void: return TypeKind::Void;
        case clang::BuiltinType::Bool: return TypeKind::Bool;
        case clang::BuiltinType::Char_S:
        case clang::BuiltinType::Char_U: return TypeKind::Char;
        case clang::BuiltinType::SChar: return TypeKind::SignedChar;
        case clang::BuiltinType::UChar: return TypeKind::UnsignedChar;
        case clang::BuiltinType::Short: return TypeKind::Short;
        case clang::BuiltinType::UShort: return TypeKind::UnsignedShort;
        case clang::BuiltinType::Int: return TypeKind::Int;
        case clang::BuiltinType::UInt: return TypeKind::UnsignedInt;
        case clang::BuiltinType::Long: return TypeKind::Long;
        case clang::BuiltinType::ULong: return TypeKind::UnsignedLong;
        case clang::BuiltinType::LongLong: return TypeKind::LongLong;
        case clang::BuiltinType::ULongLong: return TypeKind::UnsignedLongLong;
        case clang::BuiltinType::Int128: return TypeKind::Int128;
        case clang::BuiltinType::UInt128: return TypeKind::UnsignedInt128;
        case clang::BuiltinType::Float16: return TypeKind::Float16;
        case clang::BuiltinType::Float: return TypeKind::Float;
        case clang::BuiltinType::Double: return TypeKind::Double;
        case clang::BuiltinType::LongDouble: return TypeKind::LongDouble;
        default: return TypeKind::Unsupported;
        }
    }

    uint32_t type_read(clang::QualType type) {
        auto known = type_rows.find(type.getAsOpaquePtr());
        if (known != type_rows.end()) return known->second;
        Type row = type_convert(type);
        if (type.isConstQualified()) row.flags |= Type_CONST;
        if (type.isVolatileQualified()) row.flags |= Type_VOLATILE;
        return type_add(type, row);
    }

    Type type_convert(clang::QualType type) {
        const clang::Type *node = type.getTypePtr();
        if (const auto *alias = llvm::dyn_cast<clang::TypedefType>(node)) {
            Type row = type_of(TypeKind::Alias, alias_find(*alias->getDecl()));
            if (header.aliases[row.first].alignment == ALIAS_ALIGNED_LESS) row.flags |= Type_UNDERALIGNED;
            return row;
        }
        if (const auto *builtin = llvm::dyn_cast<clang::BuiltinType>(node)) {
            auto kind = builtin_kind(builtin->getKind());
            if (kind != TypeKind::Unsupported) return type_of(kind);
        } else if (const auto *pointer = llvm::dyn_cast<clang::PointerType>(node)) {
            return type_of(TypeKind::Pointer, type_read(pointer->getPointeeType()));
        } else if (const auto *array = llvm::dyn_cast<clang::ConstantArrayType>(node)) {
            if (array->getSize().getActiveBits() <= 32) {
                auto count = static_cast<uint32_t>(array->getSize().getZExtValue());
                return type_of(TypeKind::Array, type_read(array->getElementType()), 0, count);
            }
        } else if (const auto *flexible = llvm::dyn_cast<clang::IncompleteArrayType>(node)) {
            return type_of(TypeKind::FlexibleArray, type_read(flexible->getElementType()));
        } else if (const auto *vector = llvm::dyn_cast<clang::VectorType>(node)) {
            return type_of(TypeKind::Vector, type_read(vector->getElementType()), 0, vector->getNumElements());
        } else if (const auto *record = llvm::dyn_cast<clang::RecordType>(node)) {
            return type_of(TypeKind::Record, record_find(*record->getDecl()));
        } else if (const auto *enumeration = llvm::dyn_cast<clang::EnumType>(node)) {
            return type_of(TypeKind::Enum, enum_find(*enumeration->getDecl()));
        } else if (const auto *function = llvm::dyn_cast<clang::FunctionType>(node)) {
            return function_convert(*function);
        } else {
            auto next = type.getSingleStepDesugaredType(*context);
            if (next != type) {
                Type row = header.types[type_read(next)];
                // `size_t` and `ptrdiff_t` as clang itself writes them, `sizeof`'s type among them.
                if (llvm::isa<clang::PredefinedSugarType>(node)) {
                    row.kind = next->isSignedIntegerType() ? TypeKind::LongLong : TypeKind::UnsignedLongLong;
                    row.flags |= Type_SIZE;
                }
                return row;
            }
        }
        auto name = header.text_add(type.getAsString());
        return type_of(TypeKind::Unsupported, name.start, name.length);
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
        Type row = type_of(TypeKind::Function, result, start, static_cast<uint32_t>(parameters.size()));
        if (!prototype) row.flags |= Type_UNPROTOTYPED;
        if (prototype && prototype->isVariadic()) row.flags |= Type_VARIADIC;
        if (function.getCallConv() != clang::CC_C) row.flags |= Type_FOREIGN_CONVENTION;
        return row;
    }

    Header &header;
    llvm::StringRef root;
    const std::vector<MacroFound> &found;
    std::vector<uint32_t> &fixed;
    clang::ASTContext *context = nullptr;
    llvm::StringSet<> names_seen;
    llvm::DenseSet<const clang::FunctionDecl *> functions_seen;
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
bool action_run(const HeaderRequest &request, Header &header, std::string main, clang::FrontendAction &action) {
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

void header_read(const HeaderRequest &request, Header &header) {
    std::string include = "#include \"" + request.header.str() + "\"\n";
    std::vector<MacroFound> found;
    MacrosAction macros(request.root, found);
    action_run(request, header, include, macros);
    // An error of the preprocessor, as of a file that is missing, tells more than what stands behind it.
    if (macros.refusal && !header.findings.empty()) return;
    // The parse gives every error again, in its own order among those only a parse finds.
    header = Header();
    if (macros.refusal) {
        const auto &[message, path, offset] = *macros.refusal;
        header.findings.push_back({header.text_add(message), header.file_find(path), offset});
        return;
    }
    std::string main = include + "typedef int " + HEADER_END.str() + ";\n";
    for (size_t index = 0; index < found.size(); index++) {
        if (found[index].kind == MacroKind::Integer) {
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
    HeaderRequest request{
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
