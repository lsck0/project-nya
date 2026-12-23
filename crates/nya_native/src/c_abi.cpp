// The C++ side of `c_abi.rs`: how clang passes C signatures on one target, R-303. The caller's flat tables of types
// become declarations in an empty translation unit, whose layouts clang computes and this file only compares with the
// caller's, and clang's own classification of each signature is copied out. No file is read and no source is parsed.

#include <algorithm>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "clang/AST/ASTContext.h"
#include "clang/AST/Attr.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/RecordLayout.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/CodeGen/CGFunctionInfo.h"
#include "clang/CodeGen/CodeGenABITypes.h"
#include "clang/CodeGen/ModuleBuilder.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "llvm/IR/DataLayout.h"
#include "llvm/IR/DerivedTypes.h"
#include "llvm/IR/LLVMContext.h"
#include "llvm/IR/Module.h"
#include "llvm/Support/VirtualFileSystem.h"
#include "llvm/TargetParser/Triple.h"

namespace {

// ------------------------------------------------------------------------------------------------------------ tables

constexpr uint32_t NONE = UINT32_MAX;
// The widest alignment a record passed by value may have, R-303.
constexpr uint32_t RECORD_ALIGN_MAX = 16;

// The tables `c_abi.rs` mirrors field for field, its const asserts holding each size to the one asserted here.

enum TypeKind : uint32_t { VOID, BOOL, UNSIGNED, SIGNED, FLOAT, POINTER, VECTOR, RECORD, UNION };

struct Type {
    uint32_t kind;
    uint32_t align_bytes;
    uint64_t size_bytes;
    uint32_t first;
    uint32_t count;
};

struct Field {
    uint64_t offset_bits;
    uint32_t type_id;
    uint32_t count;
    uint32_t bits;
    uint32_t align_bytes;
};

struct Signature {
    uint32_t result;
    uint32_t parameters_start;
    uint32_t parameters_count;
};

enum PassingKind : uint32_t { IGNORE, DIRECT, INDIRECT };

struct Passing {
    uint32_t kind;
    uint32_t align_bytes;
    uint32_t by_value;
    uint32_t parts_start;
    uint32_t parts_count;
};

enum PartKind : uint8_t { PART_INTEGER, PART_FLOAT, PART_POINTER };
enum PartExtension : uint8_t { EXTEND_NONE, EXTEND_ZERO, EXTEND_SIGN };

struct Part {
    uint64_t offset_bytes;
    uint32_t bits;
    uint32_t lanes;
    uint32_t count;
    uint8_t kind;
    uint8_t extension;
    uint16_t padding;
};

static_assert(sizeof(Type) == 24 && sizeof(Field) == 24 && sizeof(Signature) == 12);
static_assert(sizeof(Passing) == 20 && sizeof(Part) == 24);

struct Request {
    const char *triple;
    const Type *types;
    size_t types_count;
    const Field *fields;
    const uint32_t *parameters;
    const Signature *signatures;
    size_t signatures_count;
};

struct Answer {
    std::vector<Passing> passings;
    std::vector<Part> parts;
    std::string error;
};

// ----------------------------------------------------------------------------------------------------------- the unit

// An empty C translation unit for one target, and the code generator that classifies its types.
class Unit {
public:
    // riscv64 is RV64GC with lp64d on every row, as nya's own code there is, though clang's driver takes another for
    // `none`: C sources are compiled with the same two.
    bool open(const char *triple_name) {
        llvm::Triple triple(triple_name);
        std::vector<const char *> arguments = {"-triple", triple_name, "-x", "c", "-std=c17", "-ffreestanding"};
        if (triple.isRISCV64()) {
            for (const char *word : {"-target-abi", "lp64d", "-target-feature", "+m", "-target-feature", "+a",
                                     "-target-feature", "+f", "-target-feature", "+d", "-target-feature", "+c"}) {
                arguments.push_back(word);
            }
        }
        arguments.push_back("signatures.c");
        auto files = llvm::makeIntrusiveRefCnt<llvm::vfs::InMemoryFileSystem>();
        compiler.createVirtualFileSystem(files, new clang::IgnoringDiagConsumer());
        compiler.createDiagnostics(new clang::IgnoringDiagConsumer(), true);
        if (!clang::CompilerInvocation::CreateFromArgs(
                compiler.getInvocation(), arguments, compiler.getDiagnostics()
            )) {
            return false;
        }
        if (!compiler.createTarget()) return false;
        compiler.createFileManager();
        compiler.createSourceManager();
        compiler.createPreprocessor(clang::TU_Complete);
        compiler.createASTContext();
        generator = clang::CreateLLVMCodeGen(compiler, "signatures", context);
        generator->Initialize(compiler.getASTContext());
        return !compiler.getDiagnostics().hasErrorOccurred();
    }

    clang::ASTContext &ast() { return compiler.getASTContext(); }
    clang::CodeGen::CodeGenModule &module() { return generator->CGM(); }
    const llvm::DataLayout &data_layout() { return generator->GetModule()->getDataLayout(); }

private:
    llvm::LLVMContext context;
    clang::CompilerInstance compiler;
    std::unique_ptr<clang::CodeGenerator> generator;
};

// ------------------------------------------------------------------------------------------------------ types to clang

// The caller's types as clang's, in the caller's order, every field's type before its record. Sets `answer.error` and
// stops at the first clang does not hold as the caller laid it out.
class Types {
public:
    Types(Unit &unit, const Request &request, Answer &answer) : ast(unit.ast()), request(request), answer(answer) {}

    bool build() {
        for (size_t index = 0; index < request.types_count; index++) {
            const Type &type = request.types[index];
            clang::QualType built = type_build(type);
            if (built.isNull()) {
                if (answer.error.empty()) refuse(index, "clang has no C type of its kind and size on this target");
                return false;
            }
            bool is_sized = type.kind != VOID;
            if (is_sized && (ast.getTypeSizeInChars(built).getQuantity() != static_cast<int64_t>(type.size_bytes) ||
                             ast.getTypeAlignInChars(built).getQuantity() != type.align_bytes)) {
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

    clang::QualType type_build(const Type &type) {
        unsigned bits = static_cast<unsigned>(type.size_bytes * 8);
        switch (type.kind) {
        case VOID: return ast.VoidTy;
        case BOOL: return ast.BoolTy;
        case UNSIGNED:
        case SIGNED: return ast.getIntTypeForBitwidth(bits, type.kind == SIGNED);
        case FLOAT:
            if (bits == 16) return ast.getTargetInfo().hasFloat16Type() ? ast.Float16Ty : clang::QualType();
            return bits == 32 ? ast.FloatTy : bits == 64 ? ast.DoubleTy : clang::QualType();
        case POINTER: return ast.VoidPtrTy;
        case VECTOR: return ast.getVectorType(all[type.first], type.count, clang::VectorKind::Generic);
        default: return record_build(type);
        }
    }

    clang::Expr *constant(uint32_t number) {
        llvm::APInt value(32, number);
        auto *literal = clang::IntegerLiteral::Create(ast, value, ast.IntTy, clang::SourceLocation());
        return clang::ConstantExpr::Create(ast, literal, clang::APValue(llvm::APSInt(value)));
    }

    clang::AlignedAttr *aligned(uint32_t bytes) {
        return clang::AlignedAttr::CreateImplicit(ast, true, constant(bytes));
    }

    clang::QualType record_build(const Type &type) {
        auto *unit = ast.getTranslationUnitDecl();
        clang::SourceLocation nowhere;
        auto tag = type.kind == UNION ? clang::TagTypeKind::Union : clang::TagTypeKind::Struct;
        auto *record = clang::RecordDecl::Create(ast, tag, unit, nowhere, nowhere, nullptr);
        record->startDefinition();
        unsigned align_natural = 1;
        for (uint32_t index = 0; index < type.count; index++) {
            const Field &field = request.fields[type.first + index];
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

// One LLVM value as a part: a scalar, a vector or an array of either scalars.
std::optional<Part> part_of(llvm::Type *type, uint64_t offset) {
    Part part{offset, 0, 0, 0, PART_INTEGER, EXTEND_NONE, 0};
    if (auto *array = llvm::dyn_cast<llvm::ArrayType>(type)) {
        part.count = static_cast<uint32_t>(array->getNumElements());
        type = array->getElementType();
    }
    if (auto *vector = llvm::dyn_cast<llvm::FixedVectorType>(type)) {
        part.lanes = vector->getNumElements();
        type = vector->getElementType();
    }
    if (type->isPointerTy()) {
        part.kind = PART_POINTER;
        part.bits = 64;
    } else if (type->isIntegerTy()) {
        // A `_Bool` is an `i1` to clang alone; its value is the byte holding 0 or 1.
        part.bits = std::max(type->getIntegerBitWidth(), 8u);
    } else if (type->isHalfTy() || type->isFloatTy() || type->isDoubleTy()) {
        part.kind = PART_FLOAT;
        part.bits = type->getPrimitiveSizeInBits().getFixedValue();
    } else {
        return std::nullopt;
    }
    return part;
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
    auto part = part_of(type, offset);
    if (part) answer.parts.push_back(*part);
    return part.has_value();
}

// Copies one decision into `answer`, or says which clang kind has no passing here.
const char *passing_add(
    const clang::CodeGen::ABIArgInfo &information, bool is_result, const llvm::DataLayout &data_layout, Answer &answer
) {
    Passing passing{IGNORE, 0, 0, static_cast<uint32_t>(answer.parts.size()), 0};
    auto parts_add = [&](llvm::Type *type, uint64_t offset, bool is_padding_array) {
        auto *structure = llvm::dyn_cast<llvm::StructType>(type);
        if (!structure) {
            auto part = part_of(type, offset);
            if (part) answer.parts.push_back(*part);
            return part.has_value();
        }
        const llvm::StructLayout *layout = data_layout.getStructLayout(structure);
        for (unsigned index = 0; index < structure->getNumElements(); index++) {
            llvm::Type *element = structure->getElementType(index);
            if (is_padding_array && clang::CodeGen::ABIArgInfo::isPaddingForCoerceAndExpand(element)) continue;
            auto part = part_of(element, offset + layout->getElementOffset(index).getFixedValue());
            if (!part) return false;
            answer.parts.push_back(*part);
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
        passing.kind = DIRECT;
        passing.align_bytes = information.isDirect() ? information.getDirectAlign() : 0;
        if (information.isExtend()) {
            answer.parts.back().extension =
                information.isSignExt() ? EXTEND_SIGN : information.isZeroExt() ? EXTEND_ZERO : EXTEND_NONE;
        }
        break;
    }
    case clang::CodeGen::ABIArgInfo::CoerceAndExpand:
        if (!parts_add(information.getCoerceAndExpandType(), 0, true)) return "an expanded type";
        passing.kind = DIRECT;
        break;
    case clang::CodeGen::ABIArgInfo::Indirect:
        if (information.getInReg() || information.getIndirectRealign()) return "a forced register or a realigned copy";
        passing.kind = INDIRECT;
        passing.align_bytes = static_cast<uint32_t>(information.getIndirectAlign().getQuantity());
        passing.by_value = !is_result && information.getIndirectByVal();
        break;
    default: return "a kind of its own";
    }
    passing.parts_count = static_cast<uint32_t>(answer.parts.size()) - passing.parts_start;
    answer.passings.push_back(passing);
    return nullptr;
}

void classify(const Request &request, Answer &answer) {
    Unit unit;
    if (!unit.open(request.triple)) {
        answer.error = std::string("clang has no target `") + request.triple + "`";
        return;
    }
    Types types(unit, request, answer);
    if (!types.build()) return;
    auto &ast = unit.ast();
    for (size_t index = 0; index < request.signatures_count; index++) {
        const Signature &signature = request.signatures[index];
        std::vector<clang::QualType> parameters;
        auto is_over_aligned = [&](uint32_t type_id) {
            const Type &type = request.types[type_id];
            return (type.kind == RECORD || type.kind == UNION) && type.align_bytes > RECORD_ALIGN_MAX;
        };
        bool is_refused = is_over_aligned(signature.result);
        for (uint32_t place = 0; place < signature.parameters_count; place++) {
            uint32_t type_id = request.parameters[signature.parameters_start + place];
            is_refused |= is_over_aligned(type_id);
            parameters.push_back(types[type_id]);
        }
        std::string name = "C signature " + std::to_string(index);
        if (is_refused) {
            answer.error = name + " passes a record aligned over 16 bytes by value";
            return;
        }
        clang::QualType function = ast.getFunctionType(types[signature.result], parameters, {});
        const auto &information = clang::CodeGen::arrangeFreeFunctionType(
            unit.module(), ast.getCanonicalType(function).castAs<clang::FunctionProtoType>()
        );
        const char *unknown = passing_add(information.getReturnInfo(), true, unit.data_layout(), answer);
        for (const auto &argument : information.arguments()) {
            if (unknown) break;
            unknown = passing_add(argument.info, false, unit.data_layout(), answer);
        }
        if (unknown) {
            answer.error = name + " takes a decision of clang's not copied yet, " + unknown;
            return;
        }
    }
}

struct Slices {
    const Passing *passings;
    size_t passings_count;
    const Part *parts;
    size_t parts_count;
    const char *error;
    size_t error_length;
};

}  // namespace

extern "C" {

Answer *nya_c_abi_classify(const Request *request, Slices *slices) {
    auto answer = std::make_unique<Answer>();
    classify(*request, *answer);
    *slices = {answer->passings.data(), answer->passings.size(), answer->parts.data(),
               answer->parts.size(),    answer->error.data(),    answer->error.size()};
    return answer.release();
}

void nya_c_abi_free(Answer *answer) { delete answer; }
}
