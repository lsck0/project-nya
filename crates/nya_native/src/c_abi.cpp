// The C++ side of `c_abi.rs`: how clang passes C signatures on one target, R-303. The caller's flat tables of types
// become declarations in an empty translation unit, whose layouts clang computes and this file only compares with the
// caller's, and clang's own classification of each signature is copied out. No file is read and no source is parsed.

#include <algorithm>
#include <memory>
#include <string>
#include <vector>

#include "clang/AST/ASTContext.h"
#include "clang/AST/Attr.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/RecordLayout.h"
#include "clang/Basic/Builtins.h"
#include "clang/Basic/CodeGenOptions.h"
#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticIDs.h"
#include "clang/Basic/DiagnosticOptions.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/IdentifierTable.h"
#include "clang/Basic/LangOptions.h"
#include "clang/Basic/LangStandard.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Basic/TargetOptions.h"
#include "clang/CodeGen/CGFunctionInfo.h"
#include "clang/CodeGen/CodeGenABITypes.h"
#include "clang/CodeGen/ModuleBuilder.h"
#include "clang/Lex/HeaderSearchOptions.h"
#include "clang/Lex/PreprocessorOptions.h"
#include "llvm/ADT/SmallVector.h"
#include "llvm/ADT/StringRef.h"
#include "llvm/IR/DataLayout.h"
#include "llvm/IR/DerivedTypes.h"
#include "llvm/IR/LLVMContext.h"
#include "llvm/IR/Module.h"
#include "llvm/Support/VirtualFileSystem.h"
#include "llvm/TargetParser/Triple.h"

namespace {

// ------------------------------------------------------------------------------------------------------------ tables

// The rows `c_abi.rs` declares, which `build.rs` writes in C++.
#include "tables.h"

// The widest alignment a record passed by value may have, R-303.
constexpr uint32_t RECORD_ALIGN_MAX = 16;

static_assert(sizeof(CType) == 24 && sizeof(CField) == 24 && sizeof(CSignature) == 16);
static_assert(sizeof(Passing) == 20 && sizeof(Part) == 24);

struct Answer {
    std::vector<Passing> passings;
    std::vector<Part> parts;
    std::string error;
};

// ----------------------------------------------------------------------------------------------------------- the unit

// An empty C translation unit for one target, and the code generator that classifies its types. It is put together
// from its parts, since a `CompilerInstance` also prepares the reading of source, half its cost: a command line and a
// preprocessor with the target's macros.
class Unit {
public:
    explicit Unit(const Request &request) : target_options(target_options_of(request)) {}

    bool open() {
        target = clang::TargetInfo::CreateTargetInfo(diagnostics, target_options);
        if (!target) return false;
        std::vector<std::string> includes;
        clang::LangOptions::setLangDefaults(
            language, clang::Language::C, target->getTriple(), includes, clang::LangStandard::lang_c17
        );
        language.Freestanding = true;
        target->adjust(diagnostics, language, nullptr);
        context.emplace(language, sources, identifiers, selectors, builtins, clang::TU_Complete);
        context->InitBuiltinTypes(*target);
        generator = clang::CreateLLVMCodeGen(
            diagnostics, "signatures", no_files, header_options, preprocessor_options, code_options, llvm_context
        );
        generator->Initialize(*context);
        return !diagnostics.hasErrorOccurred();
    }

    clang::ASTContext &ast() { return *context; }
    clang::CodeGen::CodeGenModule &module() { return generator->CGM(); }
    const llvm::DataLayout &data_layout() { return generator->GetModule()->getDataLayout(); }

private:
    // The ABI and the features are those of nya's own code on the target's every system, though clang's driver takes
    // others for some.
    static clang::TargetOptions target_options_of(const Request &request) {
        clang::TargetOptions options;
        options.Triple = request.triple;
        if (request.abi) options.ABI = request.abi;
        llvm::SmallVector<llvm::StringRef> features;
        llvm::StringRef(request.features).split(features, ',', -1, false);
        for (llvm::StringRef feature : features) options.FeaturesAsWritten.push_back(feature.str());
        return options;
    }

    // Each member refers to earlier ones, so they are destroyed in the reverse order.
    clang::TargetOptions target_options;
    clang::DiagnosticOptions diagnostic_options;
    clang::DiagnosticsEngine diagnostics{
        clang::DiagnosticIDs::create(), diagnostic_options, new clang::IgnoringDiagConsumer()
    };
    llvm::IntrusiveRefCntPtr<clang::TargetInfo> target;
    clang::LangOptions language;
    clang::HeaderSearchOptions header_options;
    clang::PreprocessorOptions preprocessor_options;
    clang::CodeGenOptions code_options;
    llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> no_files =
        llvm::makeIntrusiveRefCnt<llvm::vfs::InMemoryFileSystem>();
    clang::FileManager files{clang::FileSystemOptions(), no_files};
    clang::SourceManager sources{diagnostics, files};
    clang::IdentifierTable identifiers;
    clang::SelectorTable selectors;
    clang::Builtin::Context builtins;
    std::optional<clang::ASTContext> context;
    llvm::LLVMContext llvm_context;
    std::unique_ptr<clang::CodeGenerator> generator;
};

// ------------------------------------------------------------------------------------------------------ types to clang

// The caller's types as clang's, in the caller's order, every field's type before its record. Sets `answer.error` and
// stops at the first clang does not hold as the caller laid it out.
class Types {
public:
    Types(Unit &unit, const Request &request, Answer &answer) : ast(unit.ast()), request(request), answer(answer) {}

    bool build() {
        all.reserve(request.types_count);
        for (size_t index = 0; index < request.types_count; index++) {
            const CType &type = request.types[index];
            clang::QualType built = type_build(type);
            if (built.isNull()) {
                if (answer.error.empty()) refuse(index, "clang has no C type of its kind and size on this target");
                return false;
            }
            if (type.kind != CTypeKind::Void && !is_laid_out_alike(type, built)) {
                refuse(index, "clang gives it another size or alignment");
                return false;
            }
            all.push_back(built);
        }
        return true;
    }

    clang::QualType operator[](uint32_t index) const { return all[index]; }

private:
    void refuse(size_t index, const char *reason) {
        answer.error = "C type " + std::to_string(index) + ": " + reason;
    }

    bool is_laid_out_alike(const CType &type, clang::QualType built) {
        int64_t align = ast.getTypeAlignInChars(built).getQuantity();
        // `aarch64` aligns no vector over 16 bytes, nya by the vector's size. A passing states the alignment clang
        // relies on, and in a record the difference shows in the record's own layout.
        bool is_aligned = type.kind == CTypeKind::Vector ? align <= type.align_bytes : align == type.align_bytes;
        return is_aligned && ast.getTypeSizeInChars(built).getQuantity() == static_cast<int64_t>(type.size_bytes);
    }

    clang::QualType type_build(const CType &type) {
        unsigned bits = static_cast<unsigned>(type.size_bytes * 8);
        switch (type.kind) {
        case CTypeKind::Void: return ast.VoidTy;
        case CTypeKind::Bool: return ast.BoolTy;
        case CTypeKind::Unsigned:
        case CTypeKind::Signed: return ast.getIntTypeForBitwidth(bits, type.kind == CTypeKind::Signed);
        case CTypeKind::Float:
            if (bits == 16) return ast.getTargetInfo().hasFloat16Type() ? ast.Float16Ty : clang::QualType();
            return bits == 32 ? ast.FloatTy : bits == 64 ? ast.DoubleTy : clang::QualType();
        case CTypeKind::LongDouble: return ast.LongDoubleTy;
        case CTypeKind::Pointer: return ast.VoidPtrTy;
        case CTypeKind::Vector: return ast.getVectorType(all[type.first], type.count, clang::VectorKind::Generic);
        case CTypeKind::Record:
        case CTypeKind::Union: return record_build(type);
        case CTypeKind::Undescribed: return {};
        }
        return {};
    }

    clang::Expr *constant(uint32_t number) {
        llvm::APInt value(32, number);
        auto *literal = clang::IntegerLiteral::Create(ast, value, ast.IntTy, clang::SourceLocation());
        return clang::ConstantExpr::Create(ast, literal, clang::APValue(llvm::APSInt(value)));
    }

    clang::AlignedAttr *aligned(uint32_t bytes) {
        return clang::AlignedAttr::CreateImplicit(ast, true, constant(bytes));
    }

    clang::QualType record_build(const CType &type) {
        auto *unit = ast.getTranslationUnitDecl();
        clang::SourceLocation nowhere;
        auto tag = type.kind == CTypeKind::Union ? clang::TagTypeKind::Union : clang::TagTypeKind::Struct;
        auto *record = clang::RecordDecl::Create(ast, tag, unit, nowhere, nowhere, nullptr);
        record->startDefinition();
        unsigned align_natural = 1;
        for (uint32_t index = 0; index < type.count; index++) {
            const CField &field = request.fields[type.first + index];
            clang::QualType field_type = all[field.type_id];
            align_natural = std::max({align_natural, request.types[field.type_id].align_bytes, field.align_bytes});
            if (field.count != 0) {
                field_type = ast.getConstantArrayType(
                    field_type, llvm::APInt(64, field.count), nullptr, clang::ArraySizeModifier::Normal, 0
                );
            }
            clang::Expr *width = nullptr;
            if (field.bits != NONE) width = constant(field.bits);
            // C gives a bit-field without a name no part in the record's alignment.
            auto *name = &ast.Idents.get("field_" + std::to_string(index));
            auto *declared = clang::FieldDecl::Create(
                ast, record, nowhere, nowhere, name, field_type, nullptr, width, false, clang::ICIS_NoInit
            );
            declared->setAccess(clang::AS_public);
            // Not the record's own: `aarch64` passes by the alignment of the fields, whatever the record's is.
            if (field.align_bytes != 0) declared->addAttr(aligned(field.align_bytes));
            record->addDecl(declared);
        }
        if (type.align_bytes > align_natural) record->addAttr(aligned(type.align_bytes));
        record->completeDefinition();
        const auto &layout = ast.getASTRecordLayout(record);
        for (uint32_t index = 0; index < type.count; index++) {
            if (layout.getFieldOffset(index) != request.fields[type.first + index].offset_bits) {
                refuse(all.size(), ("clang puts field " + std::to_string(index) + " elsewhere").c_str());
                return {};
            }
        }
        return ast.getCanonicalTagType(record);
    }

    clang::ASTContext &ast;
    const Request &request;
    Answer &answer;
    std::vector<clang::QualType> all;
};

// ------------------------------------------------------------------------------------------------- clang's decisions

// Adds one LLVM value as a part, a scalar, a vector or an array of either scalars, or returns false for any other.
bool part_add(llvm::Type *type, uint64_t offset, Answer &answer) {
    Part part{offset, 0, 0, 0, PartKind::Integer, PartExtension::None, 0};
    if (auto *array = llvm::dyn_cast<llvm::ArrayType>(type)) {
        part.count = static_cast<uint32_t>(array->getNumElements());
        type = array->getElementType();
    }
    if (auto *vector = llvm::dyn_cast<llvm::FixedVectorType>(type)) {
        part.lanes = vector->getNumElements();
        type = vector->getElementType();
    }
    if (type->isPointerTy()) {
        part.kind = PartKind::Pointer;
        part.bits = 64;
    } else if (type->isIntegerTy()) {
        // A `_Bool` is an `i1` to clang alone; its value is the byte holding 0 or 1.
        part.bits = std::max(type->getIntegerBitWidth(), 8u);
    } else if (
        type->isHalfTy() || type->isFloatTy() || type->isDoubleTy() || type->isX86_FP80Ty() || type->isFP128Ty()
    ) {
        part.kind = PartKind::Float;
        part.bits = type->getPrimitiveSizeInBits().getFixedValue();
    } else {
        return false;
    }
    answer.parts.push_back(part);
    return true;
}

// A result's parts, the scalars of a record at any depth, which LLVM returns one register each: `aarch64` keeps a
// homogeneous record's own type.
bool result_parts_add(llvm::Type *type, uint64_t offset, const llvm::DataLayout &data_layout, Answer &answer) {
    if (auto *structure = llvm::dyn_cast<llvm::StructType>(type)) {
        const llvm::StructLayout *layout = data_layout.getStructLayout(structure);
        for (unsigned index = 0; index < structure->getNumElements(); index++) {
            uint64_t place = offset + layout->getElementOffset(index).getFixedValue();
            if (!result_parts_add(structure->getElementType(index), place, data_layout, answer)) return false;
        }
        return true;
    }
    if (auto *array = llvm::dyn_cast<llvm::ArrayType>(type)) {
        uint64_t stride = data_layout.getTypeAllocSize(array->getElementType()).getFixedValue();
        for (uint64_t index = 0; index < array->getNumElements(); index++) {
            if (!result_parts_add(array->getElementType(), offset + index * stride, data_layout, answer)) return false;
        }
        return true;
    }
    return part_add(type, offset, answer);
}

// Copies one decision into `answer`, or says which clang kind has no passing here.
const char *passing_add(
    const clang::CodeGen::ABIArgInfo &information, bool is_result, const llvm::DataLayout &data_layout, Answer &answer
) {
    Passing passing{PassingKind::Ignore, 0, false, static_cast<uint32_t>(answer.parts.size()), 0};
    auto parts_add = [&](llvm::Type *type, uint64_t offset, bool is_padding_array) {
        auto *structure = llvm::dyn_cast<llvm::StructType>(type);
        if (!structure) return part_add(type, offset, answer);
        const llvm::StructLayout *layout = data_layout.getStructLayout(structure);
        for (unsigned index = 0; index < structure->getNumElements(); index++) {
            llvm::Type *element = structure->getElementType(index);
            if (is_padding_array && clang::CodeGen::ABIArgInfo::isPaddingForCoerceAndExpand(element)) continue;
            uint64_t place = offset + layout->getElementOffset(index).getFixedValue();
            if (!part_add(element, place, answer)) return false;
        }
        return true;
    };
    switch (information.getKind()) {
    case clang::CodeGen::ABIArgInfo::Ignore: break;
    case clang::CodeGen::ABIArgInfo::Direct:
    case clang::CodeGen::ABIArgInfo::Extend: {
        if (information.getPaddingType() || information.getInReg()) return "a padding or a forced register";
        llvm::Type *type = information.getCoerceToType();
        bool is_whole = information.isDirect() && !information.getCanBeFlattened();
        if (is_whole && !is_result && type->isStructTy() && type->getStructNumElements() > 1) {
            return "a struct passed as one value";
        }
        uint64_t offset = information.getDirectOffset();
        if (is_result ? !result_parts_add(type, offset, data_layout, answer) : !parts_add(type, offset, false)) {
            return "a coerced type";
        }
        passing.kind = PassingKind::Direct;
        passing.align_bytes = information.isDirect() ? information.getDirectAlign() : 0;
        if (information.isExtend()) {
            answer.parts.back().extension = information.isSignExt()   ? PartExtension::Sign
                                            : information.isZeroExt() ? PartExtension::Zero
                                                                      : PartExtension::None;
        }
        break;
    }
    case clang::CodeGen::ABIArgInfo::CoerceAndExpand:
        if (!parts_add(information.getCoerceAndExpandType(), 0, true)) return "an expanded type";
        passing.kind = PassingKind::Direct;
        break;
    case clang::CodeGen::ABIArgInfo::Indirect:
        if (information.getInReg() || information.getIndirectRealign()) return "a forced register or a realigned copy";
        passing.kind = PassingKind::Indirect;
        passing.align_bytes = static_cast<uint32_t>(information.getIndirectAlign().getQuantity());
        passing.is_by_value = !is_result && information.getIndirectByVal();
        break;
    default: return "a kind of its own";
    }
    passing.parts_count = static_cast<uint32_t>(answer.parts.size()) - passing.parts_start;
    answer.passings.push_back(passing);
    return nullptr;
}

void classify(const Request &request, Answer &answer) {
    Unit unit(request);
    if (!unit.open()) {
        answer.error = std::string("clang has no target `") + request.triple + "`";
        return;
    }
    Types types(unit, request, answer);
    if (!types.build()) return;
    auto &ast = unit.ast();
    size_t passings_count = request.signatures_count;
    for (size_t index = 0; index < request.signatures_count; index++) {
        passings_count += request.signatures[index].parameters_count;
    }
    answer.passings.reserve(passings_count);
    auto name_of = [](size_t index) { return "C signature " + std::to_string(index); };
    llvm::SmallVector<clang::CanQualType, 16> parameters;
    for (size_t index = 0; index < request.signatures_count; index++) {
        const CSignature &signature = request.signatures[index];
        parameters.clear();
        auto is_over_aligned = [&](uint32_t type_id) {
            const CType &type = request.types[type_id];
            bool is_record = type.kind == CTypeKind::Record || type.kind == CTypeKind::Union;
            return is_record && type.align_bytes > RECORD_ALIGN_MAX;
        };
        bool is_refused = is_over_aligned(signature.result);
        for (uint32_t place = 0; place < signature.parameters_count; place++) {
            uint32_t type_id = request.parameters[signature.parameters_start + place];
            is_refused |= is_over_aligned(type_id);
            parameters.push_back(ast.getCanonicalParamType(types[type_id]));
        }
        if (is_refused) {
            answer.error = name_of(index) + " passes a record aligned over 16 bytes by value";
            return;
        }
        clang::CodeGen::RequiredArgs required = clang::CodeGen::RequiredArgs::All;
        if (signature.fixed_count != NONE) required = clang::CodeGen::RequiredArgs(signature.fixed_count);
        const auto &information = clang::CodeGen::arrangeFreeFunctionCall(
            unit.module(), ast.getCanonicalType(types[signature.result]), parameters, {}, required
        );
        const char *unknown = passing_add(information.getReturnInfo(), true, unit.data_layout(), answer);
        for (const auto &argument : information.arguments()) {
            if (unknown) break;
            unknown = passing_add(argument.info, false, unit.data_layout(), answer);
        }
        if (unknown) {
            answer.error = name_of(index) + " takes a decision of clang's not copied yet, " + unknown;
            return;
        }
    }
}

}  // namespace

extern "C" {

Answer *nya_c_abi_classify(const Request *request, Slices *slices) {
    auto answer = std::make_unique<Answer>();
    classify(*request, *answer);
    *slices = {{answer->passings.data(), answer->passings.size()},
               {answer->parts.data(), answer->parts.size()},
               {answer->error.data(), answer->error.size()}};
    return answer.release();
}

void nya_c_abi_free(Answer *answer) { delete answer; }
}
