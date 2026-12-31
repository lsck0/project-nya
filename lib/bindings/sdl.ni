//! Written by `nya bind SDL.h`, never by hand, for x86_64-linux.
scope sdl;

pub const SDL_SIZE_MAX: c_ulong = 18446744073709551615;
pub const Sint8 := s8;
pub const SDL_MAX_SINT8: Sint8 = 127;
pub const SDL_MIN_SINT8: Sint8 = -128;
pub const Uint8 := u8;
pub const SDL_MAX_UINT8: Uint8 = 255;
pub const SDL_MIN_UINT8: Uint8 = 0;
pub const Sint16 := s16;
pub const SDL_MAX_SINT16: Sint16 = 32767;
pub const SDL_MIN_SINT16: Sint16 = -32768;
pub const Uint16 := u16;
pub const SDL_MAX_UINT16: Uint16 = 65535;
pub const SDL_MIN_UINT16: Uint16 = 0;
pub const Sint32 := s32;
pub const SDL_MAX_SINT32: Sint32 = 2147483647;
pub const SDL_MIN_SINT32: Sint32 = -2147483648;
pub const Uint32 := u32;
pub const SDL_MAX_UINT32: Uint32 = 4294967295;
pub const SDL_MIN_UINT32: Uint32 = 0;
pub const Sint64 := s64;
pub const SDL_MAX_SINT64: s64 = 9223372036854775807;
pub const SDL_MIN_SINT64: s64 = -9223372036854775808;
pub const Uint64 := u64;
pub const SDL_MAX_UINT64: u64 = 18446744073709551615;
pub const SDL_MIN_UINT64: u64 = 0;
pub const SDL_Time := Sint64;
pub const SDL_MAX_TIME: s64 = 9223372036854775807;
pub const SDL_MIN_TIME: s64 = -9223372036854775808;
pub const SDL_FLT_EPSILON: c_float = 1.1920929e-7;
pub const SDL_PRIs64: *u8 = "ld";
pub const SDL_PRIu64: *u8 = "lu";
pub const SDL_PRIx64: *u8 = "lx";
pub const SDL_PRIX64: *u8 = "lX";
pub const SDL_PRIs32: *u8 = "d";
pub const SDL_PRIu32: *u8 = "u";
pub const SDL_PRIx32: *u8 = "x";
pub const SDL_PRIX32: *u8 = "X";
pub const SDL_PRILL_PREFIX: *u8 = "ll";
pub const SDL_PRILLd: *u8 = "lld";
pub const SDL_PRILLu: *u8 = "llu";
pub const SDL_PRILLx: *u8 = "llx";
pub const SDL_PRILLX: *u8 = "llX";
pub const SDL_PRISZ_PREFIX: *u8 = "z";
pub const SDL_PRISZu: *u8 = "zu";
pub const SDL_PRISZx: *u8 = "zx";
pub const SDL_PRISZX: *u8 = "zX";

@c_layout
pub const SDL_alignment_test := struct {
    a: Uint8 = 0;
    b: ?*mut u8 = .none;
};

pub const SDL_DUMMY_ENUM := enum open u32 {
    DUMMY_ENUM_VALUE = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_malloc: fn(size: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_calloc: fn(nmemb: u64, size: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_realloc: fn(mem: ?*mut u8, size: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_free: fn(mem: ?*mut u8);

pub const SDL_malloc_func := ?c_fn(fn(argument_0: u64) -> ?*mut u8);
pub const SDL_calloc_func := ?c_fn(fn(argument_0: u64, argument_1: u64) -> ?*mut u8);
pub const SDL_realloc_func := ?c_fn(fn(argument_0: ?*mut u8, argument_1: u64) -> ?*mut u8);
pub const SDL_free_func := ?c_fn(fn(argument_0: ?*mut u8));

@c_import(.{ library = "sdl" })
pub const SDL_GetOriginalMemoryFunctions: fn(
    malloc_func: ?*mut SDL_malloc_func,
    calloc_func: ?*mut SDL_calloc_func,
    realloc_func: ?*mut SDL_realloc_func,
    free_func: ?*mut SDL_free_func,
);

@c_import(.{ library = "sdl" })
pub const SDL_GetMemoryFunctions: fn(
    malloc_func: ?*mut SDL_malloc_func,
    calloc_func: ?*mut SDL_calloc_func,
    realloc_func: ?*mut SDL_realloc_func,
    free_func: ?*mut SDL_free_func,
);

@c_import(.{ library = "sdl" })
pub const SDL_SetMemoryFunctions: fn(
    malloc_func: SDL_malloc_func,
    calloc_func: SDL_calloc_func,
    realloc_func: SDL_realloc_func,
    free_func: SDL_free_func,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_aligned_alloc: fn(alignment: u64, size: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_aligned_alloc_zero: fn(alignment: u64, size: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_aligned_free: fn(mem: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_GetNumAllocations: fn() -> c_int;

@opaque
pub const SDL_Environment := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_GetEnvironment: fn() -> ?*mut SDL_Environment;

@c_import(.{ library = "sdl" })
pub const SDL_CreateEnvironment: fn(populated: b8) -> ?*mut SDL_Environment;

@c_import(.{ library = "sdl" })
pub const SDL_GetEnvironmentVariable: fn(env: ?*mut SDL_Environment, name: ?*u8) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetEnvironmentVariables: fn(env: ?*mut SDL_Environment) -> ?*mut ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_SetEnvironmentVariable: fn(env: ?*mut SDL_Environment, name: ?*u8, value: ?*u8, overwrite: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnsetEnvironmentVariable: fn(env: ?*mut SDL_Environment, name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyEnvironment: fn(env: ?*mut SDL_Environment);

@c_import(.{ library = "sdl" })
pub const SDL_getenv: fn(name: ?*u8) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_getenv_unsafe: fn(name: ?*u8) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_setenv_unsafe: fn(name: ?*u8, value: ?*u8, overwrite: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_unsetenv_unsafe: fn(name: ?*u8) -> c_int;

pub const SDL_CompareCallback := ?c_fn(fn(argument_0: ?*u8, argument_1: ?*u8) -> c_int);

@c_import(.{ library = "sdl" })
pub const SDL_qsort: fn(base: ?*mut u8, nmemb: u64, size: u64, compare: SDL_CompareCallback);

@c_import(.{ library = "sdl" })
pub const SDL_bsearch: fn(key: ?*u8, base: ?*u8, nmemb: u64, size: u64, compare: SDL_CompareCallback) -> ?*mut u8;

pub const SDL_CompareCallback_r := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8) -> c_int);

@c_import(.{ library = "sdl" })
pub const SDL_qsort_r: fn(base: ?*mut u8, nmemb: u64, size: u64, compare: SDL_CompareCallback_r, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_bsearch_r: fn(
    key: ?*u8,
    base: ?*u8,
    nmemb: u64,
    size: u64,
    compare: SDL_CompareCallback_r,
    userdata: ?*mut u8,
) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_abs: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isalpha: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isalnum: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isblank: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_iscntrl: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isdigit: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isxdigit: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_ispunct: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isspace: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isupper: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_islower: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isprint: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isgraph: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_toupper: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_tolower: fn(x: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_crc16: fn(crc: Uint16, data: ?*u8, len: u64) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_crc32: fn(crc: Uint32, data: ?*u8, len: u64) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_murmur3_32: fn(data: ?*u8, len: u64, seed: Uint32) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_memcpy: fn(dst: ?*mut u8, src: ?*u8, len: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_memmove: fn(dst: ?*mut u8, src: ?*u8, len: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_memset: fn(dst: ?*mut u8, c: c_int, len: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_memset4: fn(dst: ?*mut u8, val: Uint32, dwords: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_memcmp: fn(s1: ?*u8, s2: ?*u8, len: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcslen: fn(wstr: ?*c_int) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_wcsnlen: fn(wstr: ?*c_int, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_wcslcpy: fn(dst: ?*mut c_int, src: ?*c_int, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_wcslcat: fn(dst: ?*mut c_int, src: ?*c_int, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_wcsdup: fn(wstr: ?*c_int) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcsstr: fn(haystack: ?*c_int, needle: ?*c_int) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcsnstr: fn(haystack: ?*c_int, needle: ?*c_int, maxlen: u64) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcscmp: fn(str1: ?*c_int, str2: ?*c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcsncmp: fn(str1: ?*c_int, str2: ?*c_int, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcscasecmp: fn(str1: ?*c_int, str2: ?*c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcsncasecmp: fn(str1: ?*c_int, str2: ?*c_int, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_wcstol: fn(str: ?*c_int, endp: ?*mut ?*mut c_int, base: c_int) -> c_long;

@c_import(.{ library = "sdl" })
pub const SDL_wcstoul: fn(str: ?*c_int, endp: ?*mut ?*mut c_int, base: c_int) -> c_ulong;

@c_import(.{ library = "sdl" })
pub const SDL_wcstoll: fn(str: ?*c_int, endp: ?*mut ?*mut c_int, base: c_int) -> c_longlong;

@c_import(.{ library = "sdl" })
pub const SDL_wcstoull: fn(str: ?*c_int, endp: ?*mut ?*mut c_int, base: c_int) -> c_ulonglong;

@c_import(.{ library = "sdl" })
pub const SDL_strlen: fn(str: ?*u8) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_strnlen: fn(str: ?*u8, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_strlcpy: fn(dst: ?*mut u8, src: ?*u8, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_utf8strlcpy: fn(dst: ?*mut u8, src: ?*u8, dst_bytes: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_strlcat: fn(dst: ?*mut u8, src: ?*u8, maxlen: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_strdup: fn(str: ?*u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strndup: fn(str: ?*u8, maxlen: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strrev: fn(str: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strupr: fn(str: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strlwr: fn(str: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strchr: fn(str: ?*u8, c: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strrchr: fn(str: ?*u8, c: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strstr: fn(haystack: ?*u8, needle: ?*u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strnstr: fn(haystack: ?*u8, needle: ?*u8, maxlen: u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strcasestr: fn(haystack: ?*u8, needle: ?*u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_strtok_r: fn(str: ?*mut u8, delim: ?*u8, saveptr: ?*mut ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_utf8strlen: fn(str: ?*u8) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_utf8strnlen: fn(str: ?*u8, bytes: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_itoa: fn(value: c_int, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_uitoa: fn(value: c_uint, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_ltoa: fn(value: c_long, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_ultoa: fn(value: c_ulong, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_lltoa: fn(value: c_longlong, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_ulltoa: fn(value: c_ulonglong, str: ?*mut u8, radix: c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_atoi: fn(str: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_atof: fn(str: ?*u8) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_strtol: fn(str: ?*u8, endp: ?*mut ?*mut u8, base: c_int) -> c_long;

@c_import(.{ library = "sdl" })
pub const SDL_strtoul: fn(str: ?*u8, endp: ?*mut ?*mut u8, base: c_int) -> c_ulong;

@c_import(.{ library = "sdl" })
pub const SDL_strtoll: fn(str: ?*u8, endp: ?*mut ?*mut u8, base: c_int) -> c_longlong;

@c_import(.{ library = "sdl" })
pub const SDL_strtoull: fn(str: ?*u8, endp: ?*mut ?*mut u8, base: c_int) -> c_ulonglong;

@c_import(.{ library = "sdl" })
pub const SDL_strtod: fn(str: ?*u8, endp: ?*mut ?*mut u8) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_strcmp: fn(str1: ?*u8, str2: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_strncmp: fn(str1: ?*u8, str2: ?*u8, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_strcasecmp: fn(str1: ?*u8, str2: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_strncasecmp: fn(str1: ?*u8, str2: ?*u8, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_strpbrk: fn(str: ?*u8, breakset: ?*u8) -> ?*mut u8;

pub const SDL_INVALID_UNICODE_CODEPOINT: c_int = 65533;

@c_import(.{ library = "sdl" })
pub const SDL_StepUTF8: fn(pstr: ?*mut ?*u8, pslen: ?*mut u64) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_StepBackUTF8: fn(start: ?*u8, pstr: ?*mut ?*u8) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_UCS4ToUTF8: fn(codepoint: Uint32, dst: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_sscanf: fn(text: ?*u8, fmt: ?*u8) -> c_int;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_snprintf: fn(text: ?*mut u8, maxlen: u64, fmt: ?*u8) -> c_int;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_swprintf: fn(text: ?*mut c_int, maxlen: u64, fmt: ?*c_int) -> c_int;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_asprintf: fn(strp: ?*mut ?*mut u8, fmt: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_srand: fn(seed: Uint64);

@c_import(.{ library = "sdl" })
pub const SDL_rand: fn(n: Sint32) -> Sint32;

@c_import(.{ library = "sdl" })
pub const SDL_randf: fn() -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_rand_bits: fn() -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_rand_r: fn(state: ?*mut Uint64, n: Sint32) -> Sint32;

@c_import(.{ library = "sdl" })
pub const SDL_randf_r: fn(state: ?*mut Uint64) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_rand_bits_r: fn(state: ?*mut Uint64) -> Uint32;

pub const SDL_PI_D: c_double = 3.141592653589793;
pub const SDL_PI_F: c_float = 3.1415927;

@c_import(.{ library = "sdl" })
pub const SDL_acos: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_acosf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_asin: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_asinf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_atan: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_atanf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_atan2: fn(y: c_double, x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_atan2f: fn(y: c_float, x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_ceil: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_ceilf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_copysign: fn(x: c_double, y: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_copysignf: fn(x: c_float, y: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_cos: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_cosf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_exp: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_expf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_fabs: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_fabsf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_floor: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_floorf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_trunc: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_truncf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_fmod: fn(x: c_double, y: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_fmodf: fn(x: c_float, y: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_isinf: fn(x: c_double) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isinff: fn(x: c_float) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isnan: fn(x: c_double) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_isnanf: fn(x: c_float) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_log: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_logf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_log10: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_log10f: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_modf: fn(x: c_double, y: ?*mut c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_modff: fn(x: c_float, y: ?*mut c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_pow: fn(x: c_double, y: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_powf: fn(x: c_float, y: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_round: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_roundf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_lround: fn(x: c_double) -> c_long;

@c_import(.{ library = "sdl" })
pub const SDL_lroundf: fn(x: c_float) -> c_long;

@c_import(.{ library = "sdl" })
pub const SDL_scalbn: fn(x: c_double, n: c_int) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_scalbnf: fn(x: c_float, n: c_int) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_sin: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_sinf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_sqrt: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_sqrtf: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_tan: fn(x: c_double) -> c_double;

@c_import(.{ library = "sdl" })
pub const SDL_tanf: fn(x: c_float) -> c_float;

@opaque
pub const SDL_iconv_data_t := struct {};

pub const SDL_iconv_t := ?*mut SDL_iconv_data_t;

@c_import(.{ library = "sdl" })
pub const SDL_iconv_open: fn(tocode: ?*u8, fromcode: ?*u8) -> SDL_iconv_t;

@c_import(.{ library = "sdl" })
pub const SDL_iconv_close: fn(cd: SDL_iconv_t) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_iconv: fn(
    cd: SDL_iconv_t,
    inbuf: ?*mut ?*u8,
    inbytesleft: ?*mut u64,
    outbuf: ?*mut ?*mut u8,
    outbytesleft: ?*mut u64,
) -> u64;

pub const SDL_ICONV_ERROR: u64 = 18446744073709551615;
pub const SDL_ICONV_E2BIG: u64 = 18446744073709551614;
pub const SDL_ICONV_EILSEQ: u64 = 18446744073709551613;
pub const SDL_ICONV_EINVAL: u64 = 18446744073709551612;

@c_import(.{ library = "sdl" })
pub const SDL_iconv_string: fn(tocode: ?*u8, fromcode: ?*u8, inbuf: ?*u8, inbytesleft: u64) -> ?*mut u8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_size_mul_check_overflow" })
pub const SDL_size_mul_check_overflow: fn(a: u64, b: u64, ret: ?*mut u64) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_size_mul_check_overflow_builtin" })
pub const SDL_size_mul_check_overflow_builtin: fn(a: u64, b: u64, ret: ?*mut u64) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_size_add_check_overflow" })
pub const SDL_size_add_check_overflow: fn(a: u64, b: u64, ret: ?*mut u64) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_size_add_check_overflow_builtin" })
pub const SDL_size_add_check_overflow_builtin: fn(a: u64, b: u64, ret: ?*mut u64) -> b8;

pub const SDL_FunctionPointer := ?c_fn(fn());
pub const SDL_PLATFORM_LINUX: c_int = 1;
pub const SDL_PLATFORM_UNIX: c_int = 1;
pub const SDL_ASSERT_LEVEL: c_int = 2;
pub const SDL_NULL_WHILE_LOOP_CONDITION: c_int = 0;

pub const SDL_AssertState := enum open u32 {
    SDL_ASSERTION_RETRY = 0;
    SDL_ASSERTION_BREAK = 1;
    SDL_ASSERTION_ABORT = 2;
    SDL_ASSERTION_IGNORE = 3;
    SDL_ASSERTION_ALWAYS_IGNORE = 4;
};

@c_layout
pub const SDL_AssertData := struct {
    always_ignore: b8 = false;
    trigger_count: c_uint = 0;
    condition: ?*u8 = .none;
    filename: ?*u8 = .none;
    linenum: c_int = 0;
    function: ?*u8 = .none;
    next: ?*SDL_AssertData = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_ReportAssertion: fn(data: ?*mut SDL_AssertData, func: ?*u8, file: ?*u8, line: c_int) -> SDL_AssertState;

pub const SDL_AssertionHandler := ?c_fn(fn(argument_0: ?*SDL_AssertData, argument_1: ?*mut u8) -> SDL_AssertState);

@c_import(.{ library = "sdl" })
pub const SDL_SetAssertionHandler: fn(handler: SDL_AssertionHandler, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_GetDefaultAssertionHandler: fn() -> SDL_AssertionHandler;

@c_import(.{ library = "sdl" })
pub const SDL_GetAssertionHandler: fn(puserdata: ?*mut ?*mut u8) -> SDL_AssertionHandler;

@c_import(.{ library = "sdl" })
pub const SDL_GetAssertionReport: fn() -> ?*SDL_AssertData;

@c_import(.{ library = "sdl" })
pub const SDL_ResetAssertionReport: fn();

@opaque
pub const SDL_AsyncIO := struct {};

pub const SDL_AsyncIOTaskType := enum open u32 {
    SDL_ASYNCIO_TASK_READ = 0;
    SDL_ASYNCIO_TASK_WRITE = 1;
    SDL_ASYNCIO_TASK_CLOSE = 2;
};

pub const SDL_AsyncIOResult := enum open u32 {
    SDL_ASYNCIO_COMPLETE = 0;
    SDL_ASYNCIO_FAILURE = 1;
    SDL_ASYNCIO_CANCELED = 2;
};

@c_layout
pub const SDL_AsyncIOOutcome := struct {
    asyncio: ?*mut SDL_AsyncIO = .none;
    type: SDL_AsyncIOTaskType = .SDL_ASYNCIO_TASK_READ;
    result: SDL_AsyncIOResult = .SDL_ASYNCIO_COMPLETE;
    buffer: ?*mut u8 = .none;
    offset: Uint64 = 0;
    bytes_requested: Uint64 = 0;
    bytes_transferred: Uint64 = 0;
    userdata: ?*mut u8 = .none;
};

@opaque
pub const SDL_AsyncIOQueue := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_AsyncIOFromFile: fn(file: ?*u8, mode: ?*u8) -> ?*mut SDL_AsyncIO;

@c_import(.{ library = "sdl" })
pub const SDL_GetAsyncIOSize: fn(asyncio: ?*mut SDL_AsyncIO) -> Sint64;

@c_import(.{ library = "sdl" })
pub const SDL_ReadAsyncIO: fn(
    asyncio: ?*mut SDL_AsyncIO,
    ptr: ?*mut u8,
    offset: Uint64,
    size: Uint64,
    queue: ?*mut SDL_AsyncIOQueue,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteAsyncIO: fn(
    asyncio: ?*mut SDL_AsyncIO,
    ptr: ?*mut u8,
    offset: Uint64,
    size: Uint64,
    queue: ?*mut SDL_AsyncIOQueue,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CloseAsyncIO: fn(
    asyncio: ?*mut SDL_AsyncIO,
    flush: b8,
    queue: ?*mut SDL_AsyncIOQueue,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateAsyncIOQueue: fn() -> ?*mut SDL_AsyncIOQueue;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyAsyncIOQueue: fn(queue: ?*mut SDL_AsyncIOQueue);

@c_import(.{ library = "sdl" })
pub const SDL_GetAsyncIOResult: fn(queue: ?*mut SDL_AsyncIOQueue, outcome: ?*mut SDL_AsyncIOOutcome) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitAsyncIOResult: fn(
    queue: ?*mut SDL_AsyncIOQueue,
    outcome: ?*mut SDL_AsyncIOOutcome,
    timeoutMS: Sint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SignalAsyncIOQueue: fn(queue: ?*mut SDL_AsyncIOQueue);

@c_import(.{ library = "sdl" })
pub const SDL_LoadFileAsync: fn(file: ?*u8, queue: ?*mut SDL_AsyncIOQueue, userdata: ?*mut u8) -> b8;

pub const SDL_SpinLock := c_int;

@c_import(.{ library = "sdl" })
pub const SDL_TryLockSpinlock: fn(lock: ?*mut SDL_SpinLock) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LockSpinlock: fn(lock: ?*mut SDL_SpinLock);

@c_import(.{ library = "sdl" })
pub const SDL_UnlockSpinlock: fn(lock: ?*mut SDL_SpinLock);

@c_import(.{ library = "sdl" })
pub const SDL_MemoryBarrierReleaseFunction: fn();

@c_import(.{ library = "sdl" })
pub const SDL_MemoryBarrierAcquireFunction: fn();

@c_layout
pub const SDL_AtomicInt := struct {
    value: c_int = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_CompareAndSwapAtomicInt: fn(a: ?*mut SDL_AtomicInt, oldval: c_int, newval: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAtomicInt: fn(a: ?*mut SDL_AtomicInt, v: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAtomicInt: fn(a: ?*mut SDL_AtomicInt) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_AddAtomicInt: fn(a: ?*mut SDL_AtomicInt, v: c_int) -> c_int;

@c_layout
pub const SDL_AtomicU32 := struct {
    value: Uint32 = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_CompareAndSwapAtomicU32: fn(a: ?*mut SDL_AtomicU32, oldval: Uint32, newval: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAtomicU32: fn(a: ?*mut SDL_AtomicU32, v: Uint32) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetAtomicU32: fn(a: ?*mut SDL_AtomicU32) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_AddAtomicU32: fn(a: ?*mut SDL_AtomicU32, v: c_int) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_CompareAndSwapAtomicPointer: fn(a: ?*mut ?*mut u8, oldval: ?*mut u8, newval: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAtomicPointer: fn(a: ?*mut ?*mut u8, v: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAtomicPointer: fn(a: ?*mut ?*mut u8) -> ?*mut u8;

pub const SDL_AUDIO_MASK_BITSIZE: c_uint = 255;
pub const SDL_AUDIO_MASK_FLOAT: c_uint = 256;
pub const SDL_AUDIO_MASK_BIG_ENDIAN: c_uint = 4096;
pub const SDL_AUDIO_MASK_SIGNED: c_uint = 32768;

pub const SDL_AudioFormat := enum open u32 {
    SDL_AUDIO_UNKNOWN = 0;
    SDL_AUDIO_U8 = 8;
    SDL_AUDIO_S8 = 32776;
    SDL_AUDIO_S16LE = 32784;
    SDL_AUDIO_S16BE = 36880;
    SDL_AUDIO_S32LE = 32800;
    SDL_AUDIO_S32BE = 36896;
    SDL_AUDIO_F32LE = 33056;
    SDL_AUDIO_F32BE = 37152;
};
pub const SDL_AudioFormat.SDL_AUDIO_S16: SDL_AudioFormat = .SDL_AUDIO_S16LE;
pub const SDL_AudioFormat.SDL_AUDIO_S32: SDL_AudioFormat = .SDL_AUDIO_S32LE;
pub const SDL_AudioFormat.SDL_AUDIO_F32: SDL_AudioFormat = .SDL_AUDIO_F32LE;

pub const SDL_AudioDeviceID := Uint32;
pub const SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK: SDL_AudioDeviceID = 4294967295;
pub const SDL_AUDIO_DEVICE_DEFAULT_RECORDING: SDL_AudioDeviceID = 4294967294;

@c_layout
pub const SDL_AudioSpec := struct {
    format: SDL_AudioFormat = .SDL_AUDIO_UNKNOWN;
    channels: c_int = 0;
    freq: c_int = 0;
};

@opaque
pub const SDL_AudioStream := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_GetNumAudioDrivers: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDriver: fn(index: c_int) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentAudioDriver: fn() -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioPlaybackDevices: fn(count: ?*mut c_int) -> ?*mut SDL_AudioDeviceID;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioRecordingDevices: fn(count: ?*mut c_int) -> ?*mut SDL_AudioDeviceID;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDeviceName: fn(devid: SDL_AudioDeviceID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDeviceFormat: fn(
    devid: SDL_AudioDeviceID,
    spec: ?*mut SDL_AudioSpec,
    sample_frames: ?*mut c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDeviceChannelMap: fn(devid: SDL_AudioDeviceID, count: ?*mut c_int) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDeviceProperties: fn(devid: SDL_AudioDeviceID) -> SDL_PropertiesID;

pub const SDL_PROP_AUDIO_DEVICE_UNIQUE_ID_STRING: *u8 = "SDL.audio.device.unique_id";

@c_import(.{ library = "sdl" })
pub const SDL_OpenAudioDevice: fn(devid: SDL_AudioDeviceID, spec: ?*SDL_AudioSpec) -> SDL_AudioDeviceID;

@c_import(.{ library = "sdl" })
pub const SDL_IsAudioDevicePhysical: fn(devid: SDL_AudioDeviceID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_IsAudioDevicePlayback: fn(devid: SDL_AudioDeviceID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PauseAudioDevice: fn(devid: SDL_AudioDeviceID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResumeAudioDevice: fn(devid: SDL_AudioDeviceID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_AudioDevicePaused: fn(devid: SDL_AudioDeviceID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioDeviceGain: fn(devid: SDL_AudioDeviceID) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioDeviceGain: fn(devid: SDL_AudioDeviceID, gain: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CloseAudioDevice: fn(devid: SDL_AudioDeviceID);

@c_import(.{ library = "sdl" })
pub const SDL_BindAudioStreams: fn(
    devid: SDL_AudioDeviceID,
    streams: ?*?*mut SDL_AudioStream,
    num_streams: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BindAudioStream: fn(devid: SDL_AudioDeviceID, stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnbindAudioStreams: fn(streams: ?*?*mut SDL_AudioStream, num_streams: c_int);

@c_import(.{ library = "sdl" })
pub const SDL_UnbindAudioStream: fn(stream: ?*mut SDL_AudioStream);

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamDevice: fn(stream: ?*mut SDL_AudioStream) -> SDL_AudioDeviceID;

@c_import(.{ library = "sdl" })
pub const SDL_CreateAudioStream: fn(src_spec: ?*SDL_AudioSpec, dst_spec: ?*SDL_AudioSpec) -> ?*mut SDL_AudioStream;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamProperties: fn(stream: ?*mut SDL_AudioStream) -> SDL_PropertiesID;

pub const SDL_PROP_AUDIOSTREAM_AUTO_CLEANUP_BOOLEAN: *u8 = "SDL.audiostream.auto_cleanup";

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamFormat: fn(
    stream: ?*mut SDL_AudioStream,
    src_spec: ?*mut SDL_AudioSpec,
    dst_spec: ?*mut SDL_AudioSpec,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamFormat: fn(
    stream: ?*mut SDL_AudioStream,
    src_spec: ?*SDL_AudioSpec,
    dst_spec: ?*SDL_AudioSpec,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamFrequencyRatio: fn(stream: ?*mut SDL_AudioStream) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamFrequencyRatio: fn(stream: ?*mut SDL_AudioStream, ratio: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamGain: fn(stream: ?*mut SDL_AudioStream) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamGain: fn(stream: ?*mut SDL_AudioStream, gain: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamInputChannelMap: fn(stream: ?*mut SDL_AudioStream, count: ?*mut c_int) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamOutputChannelMap: fn(stream: ?*mut SDL_AudioStream, count: ?*mut c_int) -> ?*mut c_int;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamInputChannelMap: fn(stream: ?*mut SDL_AudioStream, chmap: ?*c_int, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamOutputChannelMap: fn(stream: ?*mut SDL_AudioStream, chmap: ?*c_int, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PutAudioStreamData: fn(stream: ?*mut SDL_AudioStream, buf: ?*u8, len: c_int) -> b8;

pub const SDL_AudioStreamDataCompleteCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: c_int));

@c_import(.{ library = "sdl" })
pub const SDL_PutAudioStreamDataNoCopy: fn(
    stream: ?*mut SDL_AudioStream,
    buf: ?*u8,
    len: c_int,
    callback: SDL_AudioStreamDataCompleteCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PutAudioStreamPlanarData: fn(
    stream: ?*mut SDL_AudioStream,
    channel_buffers: ?*?*u8,
    num_channels: c_int,
    num_samples: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamData: fn(stream: ?*mut SDL_AudioStream, buf: ?*mut u8, len: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamAvailable: fn(stream: ?*mut SDL_AudioStream) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioStreamQueued: fn(stream: ?*mut SDL_AudioStream) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_FlushAudioStream: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearAudioStream: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PauseAudioStreamDevice: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResumeAudioStreamDevice: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_AudioStreamDevicePaused: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LockAudioStream: fn(stream: ?*mut SDL_AudioStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockAudioStream: fn(stream: ?*mut SDL_AudioStream) -> b8;

pub const SDL_AudioStreamCallback := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_AudioStream, argument_2: c_int, argument_3: c_int),
);

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamGetCallback: fn(
    stream: ?*mut SDL_AudioStream,
    callback: SDL_AudioStreamCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioStreamPutCallback: fn(
    stream: ?*mut SDL_AudioStream,
    callback: SDL_AudioStreamCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyAudioStream: fn(stream: ?*mut SDL_AudioStream);

@c_import(.{ library = "sdl" })
pub const SDL_OpenAudioDeviceStream: fn(
    devid: SDL_AudioDeviceID,
    spec: ?*SDL_AudioSpec,
    callback: SDL_AudioStreamCallback,
    userdata: ?*mut u8,
) -> ?*mut SDL_AudioStream;

pub const SDL_AudioPostmixCallback := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: ?*SDL_AudioSpec, argument_2: ?*mut c_float, argument_3: c_int),
);

@c_import(.{ library = "sdl" })
pub const SDL_SetAudioPostmixCallback: fn(
    devid: SDL_AudioDeviceID,
    callback: SDL_AudioPostmixCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadWAV_IO: fn(
    src: ?*mut SDL_IOStream,
    closeio: b8,
    spec: ?*mut SDL_AudioSpec,
    audio_buf: ?*mut ?*mut u8,
    audio_len: ?*mut Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadWAV: fn(
    path: ?*u8,
    spec: ?*mut SDL_AudioSpec,
    audio_buf: ?*mut ?*mut u8,
    audio_len: ?*mut Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_MixAudio: fn(dst: ?*mut u8, src: ?*u8, format: SDL_AudioFormat, len: Uint32, volume: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertAudioSamples: fn(
    src_spec: ?*SDL_AudioSpec,
    src_data: ?*u8,
    src_len: c_int,
    dst_spec: ?*SDL_AudioSpec,
    dst_data: ?*mut ?*mut u8,
    dst_len: ?*mut c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetAudioFormatName: fn(format: SDL_AudioFormat) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSilenceValueForFormat: fn(format: SDL_AudioFormat) -> c_int;

pub const SDL_LIL_ENDIAN: c_int = 1234;
pub const SDL_BIG_ENDIAN: c_int = 4321;
pub const SDL_BYTEORDER: c_int = 1234;
pub const SDL_FLOATWORDORDER: c_int = 1234;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_SwapFloat" })
pub const SDL_SwapFloat: fn(x: c_float) -> c_float;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_SetError: fn(fmt: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_OutOfMemory: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetError: fn() -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearError: fn() -> b8;

@opaque
pub const SDL_Mutex := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateMutex: fn() -> ?*mut SDL_Mutex;

@c_import(.{ library = "sdl" })
pub const SDL_LockMutex: fn(mutex: ?*mut SDL_Mutex);

@c_import(.{ library = "sdl" })
pub const SDL_TryLockMutex: fn(mutex: ?*mut SDL_Mutex) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockMutex: fn(mutex: ?*mut SDL_Mutex);

@c_import(.{ library = "sdl" })
pub const SDL_DestroyMutex: fn(mutex: ?*mut SDL_Mutex);

@opaque
pub const SDL_RWLock := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateRWLock: fn() -> ?*mut SDL_RWLock;

@c_import(.{ library = "sdl" })
pub const SDL_LockRWLockForReading: fn(rwlock: ?*mut SDL_RWLock);

@c_import(.{ library = "sdl" })
pub const SDL_LockRWLockForWriting: fn(rwlock: ?*mut SDL_RWLock);

@c_import(.{ library = "sdl" })
pub const SDL_TryLockRWLockForReading: fn(rwlock: ?*mut SDL_RWLock) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_TryLockRWLockForWriting: fn(rwlock: ?*mut SDL_RWLock) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockRWLock: fn(rwlock: ?*mut SDL_RWLock);

@c_import(.{ library = "sdl" })
pub const SDL_DestroyRWLock: fn(rwlock: ?*mut SDL_RWLock);

@opaque
pub const SDL_Semaphore := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateSemaphore: fn(initial_value: Uint32) -> ?*mut SDL_Semaphore;

@c_import(.{ library = "sdl" })
pub const SDL_DestroySemaphore: fn(sem: ?*mut SDL_Semaphore);

@c_import(.{ library = "sdl" })
pub const SDL_WaitSemaphore: fn(sem: ?*mut SDL_Semaphore);

@c_import(.{ library = "sdl" })
pub const SDL_TryWaitSemaphore: fn(sem: ?*mut SDL_Semaphore) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitSemaphoreTimeout: fn(sem: ?*mut SDL_Semaphore, timeoutMS: Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SignalSemaphore: fn(sem: ?*mut SDL_Semaphore);

@c_import(.{ library = "sdl" })
pub const SDL_GetSemaphoreValue: fn(sem: ?*mut SDL_Semaphore) -> Uint32;

@opaque
pub const SDL_Condition := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateCondition: fn() -> ?*mut SDL_Condition;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyCondition: fn(cond: ?*mut SDL_Condition);

@c_import(.{ library = "sdl" })
pub const SDL_SignalCondition: fn(cond: ?*mut SDL_Condition);

@c_import(.{ library = "sdl" })
pub const SDL_BroadcastCondition: fn(cond: ?*mut SDL_Condition);

@c_import(.{ library = "sdl" })
pub const SDL_WaitCondition: fn(cond: ?*mut SDL_Condition, mutex: ?*mut SDL_Mutex);

@c_import(.{ library = "sdl" })
pub const SDL_WaitConditionTimeout: fn(cond: ?*mut SDL_Condition, mutex: ?*mut SDL_Mutex, timeoutMS: Sint32) -> b8;

pub const SDL_InitStatus := enum open u32 {
    SDL_INIT_STATUS_UNINITIALIZED = 0;
    SDL_INIT_STATUS_INITIALIZING = 1;
    SDL_INIT_STATUS_INITIALIZED = 2;
    SDL_INIT_STATUS_UNINITIALIZING = 3;
};

@c_layout
pub const SDL_InitState := struct {
    status: SDL_AtomicInt = .{};
    thread: SDL_ThreadID = 0;
    reserved: ?*mut u8 = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_ShouldInit: fn(state: ?*mut SDL_InitState) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ShouldQuit: fn(state: ?*mut SDL_InitState) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetInitialized: fn(state: ?*mut SDL_InitState, initialized: b8);

@opaque
pub const SDL_Thread := struct {};

pub const SDL_ThreadID := Uint64;
pub const SDL_TLSID := SDL_AtomicInt;

pub const SDL_ThreadPriority := enum open u32 {
    SDL_THREAD_PRIORITY_LOW = 0;
    SDL_THREAD_PRIORITY_NORMAL = 1;
    SDL_THREAD_PRIORITY_HIGH = 2;
    SDL_THREAD_PRIORITY_TIME_CRITICAL = 3;
};

pub const SDL_ThreadState := enum open u32 {
    SDL_THREAD_UNKNOWN = 0;
    SDL_THREAD_ALIVE = 1;
    SDL_THREAD_DETACHED = 2;
    SDL_THREAD_COMPLETE = 3;
};

pub const SDL_ThreadFunction := ?c_fn(fn(argument_0: ?*mut u8) -> c_int);

@c_import(.{ library = "sdl" })
pub const SDL_CreateThreadRuntime: fn(
    fn_: SDL_ThreadFunction,
    name: ?*u8,
    data: ?*mut u8,
    pfnBeginThread: SDL_FunctionPointer,
    pfnEndThread: SDL_FunctionPointer,
) -> ?*mut SDL_Thread;

@c_import(.{ library = "sdl" })
pub const SDL_CreateThreadWithPropertiesRuntime: fn(
    props: SDL_PropertiesID,
    pfnBeginThread: SDL_FunctionPointer,
    pfnEndThread: SDL_FunctionPointer,
) -> ?*mut SDL_Thread;

pub const SDL_PROP_THREAD_CREATE_ENTRY_FUNCTION_POINTER: *u8 = "SDL.thread.create.entry_function";
pub const SDL_PROP_THREAD_CREATE_NAME_STRING: *u8 = "SDL.thread.create.name";
pub const SDL_PROP_THREAD_CREATE_USERDATA_POINTER: *u8 = "SDL.thread.create.userdata";
pub const SDL_PROP_THREAD_CREATE_STACKSIZE_NUMBER: *u8 = "SDL.thread.create.stacksize";

@c_import(.{ library = "sdl" })
pub const SDL_GetThreadName: fn(thread: ?*mut SDL_Thread) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentThreadID: fn() -> SDL_ThreadID;

@c_import(.{ library = "sdl" })
pub const SDL_GetThreadID: fn(thread: ?*mut SDL_Thread) -> SDL_ThreadID;

@c_import(.{ library = "sdl" })
pub const SDL_SetCurrentThreadPriority: fn(priority: SDL_ThreadPriority) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitThread: fn(thread: ?*mut SDL_Thread, status: ?*mut c_int);

@c_import(.{ library = "sdl" })
pub const SDL_GetThreadState: fn(thread: ?*mut SDL_Thread) -> SDL_ThreadState;

@c_import(.{ library = "sdl" })
pub const SDL_DetachThread: fn(thread: ?*mut SDL_Thread);

@c_import(.{ library = "sdl" })
pub const SDL_GetTLS: fn(id: ?*mut SDL_TLSID) -> ?*mut u8;

pub const SDL_TLSDestructorCallback := ?c_fn(fn(argument_0: ?*mut u8));

@c_import(.{ library = "sdl" })
pub const SDL_SetTLS: fn(id: ?*mut SDL_TLSID, value: ?*u8, destructor: SDL_TLSDestructorCallback) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CleanupTLS: fn();

pub const SDL_PropertiesID := Uint32;

pub const SDL_PropertyType := enum open u32 {
    SDL_PROPERTY_TYPE_INVALID = 0;
    SDL_PROPERTY_TYPE_POINTER = 1;
    SDL_PROPERTY_TYPE_STRING = 2;
    SDL_PROPERTY_TYPE_NUMBER = 3;
    SDL_PROPERTY_TYPE_FLOAT = 4;
    SDL_PROPERTY_TYPE_BOOLEAN = 5;
};

pub const SDL_PROP_NAME_STRING: *u8 = "SDL.name";

@c_import(.{ library = "sdl" })
pub const SDL_GetGlobalProperties: fn() -> SDL_PropertiesID;

@c_import(.{ library = "sdl" })
pub const SDL_CreateProperties: fn() -> SDL_PropertiesID;

@c_import(.{ library = "sdl" })
pub const SDL_CopyProperties: fn(src: SDL_PropertiesID, dst: SDL_PropertiesID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LockProperties: fn(props: SDL_PropertiesID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockProperties: fn(props: SDL_PropertiesID);

pub const SDL_CleanupPropertyCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut u8));

@c_import(.{ library = "sdl" })
pub const SDL_SetPointerPropertyWithCleanup: fn(
    props: SDL_PropertiesID,
    name: ?*u8,
    value: ?*mut u8,
    cleanup: SDL_CleanupPropertyCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetPointerProperty: fn(props: SDL_PropertiesID, name: ?*u8, value: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetStringProperty: fn(props: SDL_PropertiesID, name: ?*u8, value: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetNumberProperty: fn(props: SDL_PropertiesID, name: ?*u8, value: Sint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetFloatProperty: fn(props: SDL_PropertiesID, name: ?*u8, value: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetBooleanProperty: fn(props: SDL_PropertiesID, name: ?*u8, value: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasProperty: fn(props: SDL_PropertiesID, name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPropertyType: fn(props: SDL_PropertiesID, name: ?*u8) -> SDL_PropertyType;

@c_import(.{ library = "sdl" })
pub const SDL_GetPointerProperty: fn(props: SDL_PropertiesID, name: ?*u8, default_value: ?*mut u8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetStringProperty: fn(props: SDL_PropertiesID, name: ?*u8, default_value: ?*u8) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumberProperty: fn(props: SDL_PropertiesID, name: ?*u8, default_value: Sint64) -> Sint64;

@c_import(.{ library = "sdl" })
pub const SDL_GetFloatProperty: fn(props: SDL_PropertiesID, name: ?*u8, default_value: c_float) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_GetBooleanProperty: fn(props: SDL_PropertiesID, name: ?*u8, default_value: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearProperty: fn(props: SDL_PropertiesID, name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumProperties: fn(props: SDL_PropertiesID) -> c_int;

pub const SDL_EnumeratePropertiesCallback := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: SDL_PropertiesID, argument_2: ?*u8),
);

@c_import(.{ library = "sdl" })
pub const SDL_EnumerateProperties: fn(
    props: SDL_PropertiesID,
    callback: SDL_EnumeratePropertiesCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyProperties: fn(props: SDL_PropertiesID);

pub const SDL_IOStatus := enum open u32 {
    SDL_IO_STATUS_READY = 0;
    SDL_IO_STATUS_ERROR = 1;
    SDL_IO_STATUS_EOF = 2;
    SDL_IO_STATUS_NOT_READY = 3;
    SDL_IO_STATUS_READONLY = 4;
    SDL_IO_STATUS_WRITEONLY = 5;
};

pub const SDL_IOWhence := enum open u32 {
    SDL_IO_SEEK_SET = 0;
    SDL_IO_SEEK_CUR = 1;
    SDL_IO_SEEK_END = 2;
};

@c_layout
pub const SDL_IOStreamInterface := struct {
    version: Uint32 = 0;
    size: ?c_fn(fn(argument_0: ?*mut u8) -> Sint64) = .none;
    seek: ?c_fn(fn(argument_0: ?*mut u8, argument_1: Sint64, argument_2: SDL_IOWhence) -> Sint64) = .none;
    read: ?c_fn(
        fn(argument_0: ?*mut u8, argument_1: ?*mut u8, argument_2: u64, argument_3: ?*mut SDL_IOStatus) -> u64,
    ) = .none;
    write: ?c_fn(
        fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: u64, argument_3: ?*mut SDL_IOStatus) -> u64,
    ) = .none;
    flush: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_IOStatus) -> b8) = .none;
    close: ?c_fn(fn(argument_0: ?*mut u8) -> b8) = .none;
};

@opaque
pub const SDL_IOStream := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_IOFromFile: fn(file: ?*u8, mode: ?*u8) -> ?*mut SDL_IOStream;

pub const SDL_PROP_IOSTREAM_WINDOWS_HANDLE_POINTER: *u8 = "SDL.iostream.windows.handle";
pub const SDL_PROP_IOSTREAM_STDIO_FILE_POINTER: *u8 = "SDL.iostream.stdio.file";
pub const SDL_PROP_IOSTREAM_FILE_DESCRIPTOR_NUMBER: *u8 = "SDL.iostream.file_descriptor";
pub const SDL_PROP_IOSTREAM_ANDROID_AASSET_POINTER: *u8 = "SDL.iostream.android.aasset";
pub const SDL_PROP_IOSTREAM_OPENHARMONY_RAWFILE64_POINTER: *u8 = "SDL.iostream.openharmony.rawfile64";

@c_import(.{ library = "sdl" })
pub const SDL_IOFromMem: fn(mem: ?*mut u8, size: u64) -> ?*mut SDL_IOStream;

pub const SDL_PROP_IOSTREAM_MEMORY_POINTER: *u8 = "SDL.iostream.memory.base";
pub const SDL_PROP_IOSTREAM_MEMORY_SIZE_NUMBER: *u8 = "SDL.iostream.memory.size";
pub const SDL_PROP_IOSTREAM_MEMORY_FREE_FUNC_POINTER: *u8 = "SDL.iostream.memory.free";

@c_import(.{ library = "sdl" })
pub const SDL_IOFromConstMem: fn(mem: ?*u8, size: u64) -> ?*mut SDL_IOStream;

@c_import(.{ library = "sdl" })
pub const SDL_IOFromDynamicMem: fn() -> ?*mut SDL_IOStream;

pub const SDL_PROP_IOSTREAM_DYNAMIC_MEMORY_POINTER: *u8 = "SDL.iostream.dynamic.memory";
pub const SDL_PROP_IOSTREAM_DYNAMIC_CHUNKSIZE_NUMBER: *u8 = "SDL.iostream.dynamic.chunksize";

@c_import(.{ library = "sdl" })
pub const SDL_OpenIO: fn(iface: ?*SDL_IOStreamInterface, userdata: ?*mut u8) -> ?*mut SDL_IOStream;

@c_import(.{ library = "sdl" })
pub const SDL_CloseIO: fn(context: ?*mut SDL_IOStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetIOProperties: fn(context: ?*mut SDL_IOStream) -> SDL_PropertiesID;

@c_import(.{ library = "sdl" })
pub const SDL_GetIOStatus: fn(context: ?*mut SDL_IOStream) -> SDL_IOStatus;

@c_import(.{ library = "sdl" })
pub const SDL_GetIOSize: fn(context: ?*mut SDL_IOStream) -> Sint64;

@c_import(.{ library = "sdl" })
pub const SDL_SeekIO: fn(context: ?*mut SDL_IOStream, offset: Sint64, whence: SDL_IOWhence) -> Sint64;

@c_import(.{ library = "sdl" })
pub const SDL_TellIO: fn(context: ?*mut SDL_IOStream) -> Sint64;

@c_import(.{ library = "sdl" })
pub const SDL_ReadIO: fn(context: ?*mut SDL_IOStream, ptr: ?*mut u8, size: u64) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_WriteIO: fn(context: ?*mut SDL_IOStream, ptr: ?*u8, size: u64) -> u64;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_IOprintf: fn(context: ?*mut SDL_IOStream, fmt: ?*u8) -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_FlushIO: fn(context: ?*mut SDL_IOStream) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadFile_IO: fn(src: ?*mut SDL_IOStream, datasize: ?*mut u64, closeio: b8) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadFile: fn(file: ?*u8, datasize: ?*mut u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_SaveFile_IO: fn(src: ?*mut SDL_IOStream, data: ?*u8, datasize: u64, closeio: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SaveFile: fn(file: ?*u8, data: ?*u8, datasize: u64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU8: fn(src: ?*mut SDL_IOStream, value: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS8: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU16LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS16LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU16BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS16BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU32LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS32LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU32BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS32BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU64LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS64LE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadU64BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadS64BE: fn(src: ?*mut SDL_IOStream, value: ?*mut Sint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU8: fn(dst: ?*mut SDL_IOStream, value: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS8: fn(dst: ?*mut SDL_IOStream, value: Sint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU16LE: fn(dst: ?*mut SDL_IOStream, value: Uint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS16LE: fn(dst: ?*mut SDL_IOStream, value: Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU16BE: fn(dst: ?*mut SDL_IOStream, value: Uint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS16BE: fn(dst: ?*mut SDL_IOStream, value: Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU32LE: fn(dst: ?*mut SDL_IOStream, value: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS32LE: fn(dst: ?*mut SDL_IOStream, value: Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU32BE: fn(dst: ?*mut SDL_IOStream, value: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS32BE: fn(dst: ?*mut SDL_IOStream, value: Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU64LE: fn(dst: ?*mut SDL_IOStream, value: Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS64LE: fn(dst: ?*mut SDL_IOStream, value: Sint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteU64BE: fn(dst: ?*mut SDL_IOStream, value: Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteS64BE: fn(dst: ?*mut SDL_IOStream, value: Sint64) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_MostSignificantBitIndex32" })
pub const SDL_MostSignificantBitIndex32: fn(x: Uint32) -> c_int;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_HasExactlyOneBitSet32" })
pub const SDL_HasExactlyOneBitSet32: fn(x: Uint32) -> b8;

pub const SDL_BlendMode := Uint32;
pub const SDL_BLENDMODE_NONE: c_uint = 0;
pub const SDL_BLENDMODE_BLEND: c_uint = 1;
pub const SDL_BLENDMODE_BLEND_PREMULTIPLIED: c_uint = 16;
pub const SDL_BLENDMODE_ADD: c_uint = 2;
pub const SDL_BLENDMODE_ADD_PREMULTIPLIED: c_uint = 32;
pub const SDL_BLENDMODE_MOD: c_uint = 4;
pub const SDL_BLENDMODE_MUL: c_uint = 8;
pub const SDL_BLENDMODE_INVALID: c_uint = 2147483647;

pub const SDL_BlendOperation := enum open u32 {
    SDL_BLENDOPERATION_ADD = 1;
    SDL_BLENDOPERATION_SUBTRACT = 2;
    SDL_BLENDOPERATION_REV_SUBTRACT = 3;
    SDL_BLENDOPERATION_MINIMUM = 4;
    SDL_BLENDOPERATION_MAXIMUM = 5;
};

pub const SDL_BlendFactor := enum open u32 {
    SDL_BLENDFACTOR_ZERO = 1;
    SDL_BLENDFACTOR_ONE = 2;
    SDL_BLENDFACTOR_SRC_COLOR = 3;
    SDL_BLENDFACTOR_ONE_MINUS_SRC_COLOR = 4;
    SDL_BLENDFACTOR_SRC_ALPHA = 5;
    SDL_BLENDFACTOR_ONE_MINUS_SRC_ALPHA = 6;
    SDL_BLENDFACTOR_DST_COLOR = 7;
    SDL_BLENDFACTOR_ONE_MINUS_DST_COLOR = 8;
    SDL_BLENDFACTOR_DST_ALPHA = 9;
    SDL_BLENDFACTOR_ONE_MINUS_DST_ALPHA = 10;
};

@c_import(.{ library = "sdl" })
pub const SDL_ComposeCustomBlendMode: fn(
    srcColorFactor: SDL_BlendFactor,
    dstColorFactor: SDL_BlendFactor,
    colorOperation: SDL_BlendOperation,
    srcAlphaFactor: SDL_BlendFactor,
    dstAlphaFactor: SDL_BlendFactor,
    alphaOperation: SDL_BlendOperation,
) -> SDL_BlendMode;

pub const SDL_CameraID := Uint32;

@opaque
pub const SDL_Camera := struct {};

@c_layout
pub const SDL_CameraSpec := struct {
    format: SDL_PixelFormat = .SDL_PIXELFORMAT_UNKNOWN;
    colorspace: SDL_Colorspace = .SDL_COLORSPACE_UNKNOWN;
    width: c_int = 0;
    height: c_int = 0;
    framerate_numerator: c_int = 0;
    framerate_denominator: c_int = 0;
};

pub const SDL_CameraPosition := enum open u32 {
    SDL_CAMERA_POSITION_UNKNOWN = 0;
    SDL_CAMERA_POSITION_FRONT_FACING = 1;
    SDL_CAMERA_POSITION_BACK_FACING = 2;
};

pub const SDL_CameraPermissionState := enum open s32 {
    SDL_CAMERA_PERMISSION_STATE_DENIED = -1;
    SDL_CAMERA_PERMISSION_STATE_PENDING = 0;
    SDL_CAMERA_PERMISSION_STATE_APPROVED = 1;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetNumCameraDrivers: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraDriver: fn(index: c_int) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentCameraDriver: fn() -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameras: fn(count: ?*mut c_int) -> ?*mut SDL_CameraID;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraSupportedFormats: fn(
    instance_id: SDL_CameraID,
    count: ?*mut c_int,
) -> ?*mut ?*mut SDL_CameraSpec;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraName: fn(instance_id: SDL_CameraID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraPosition: fn(instance_id: SDL_CameraID) -> SDL_CameraPosition;

@c_import(.{ library = "sdl" })
pub const SDL_OpenCamera: fn(instance_id: SDL_CameraID, spec: ?*SDL_CameraSpec) -> ?*mut SDL_Camera;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraPermissionState: fn(camera: ?*mut SDL_Camera) -> SDL_CameraPermissionState;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraID: fn(camera: ?*mut SDL_Camera) -> SDL_CameraID;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraProperties: fn(camera: ?*mut SDL_Camera) -> SDL_PropertiesID;

@c_import(.{ library = "sdl" })
pub const SDL_GetCameraFormat: fn(camera: ?*mut SDL_Camera, spec: ?*mut SDL_CameraSpec) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_AcquireCameraFrame: fn(camera: ?*mut SDL_Camera, timestampNS: ?*mut Uint64) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseCameraFrame: fn(camera: ?*mut SDL_Camera, frame: ?*mut SDL_Surface);

@c_import(.{ library = "sdl" })
pub const SDL_CloseCamera: fn(camera: ?*mut SDL_Camera);

pub const SDL_ALPHA_OPAQUE: c_int = 255;
pub const SDL_ALPHA_OPAQUE_FLOAT: c_float = 1.0;
pub const SDL_ALPHA_TRANSPARENT: c_int = 0;
pub const SDL_ALPHA_TRANSPARENT_FLOAT: c_float = 0.0;

pub const SDL_PixelType := enum open u32 {
    SDL_PIXELTYPE_UNKNOWN = 0;
    SDL_PIXELTYPE_INDEX1 = 1;
    SDL_PIXELTYPE_INDEX4 = 2;
    SDL_PIXELTYPE_INDEX8 = 3;
    SDL_PIXELTYPE_PACKED8 = 4;
    SDL_PIXELTYPE_PACKED16 = 5;
    SDL_PIXELTYPE_PACKED32 = 6;
    SDL_PIXELTYPE_ARRAYU8 = 7;
    SDL_PIXELTYPE_ARRAYU16 = 8;
    SDL_PIXELTYPE_ARRAYU32 = 9;
    SDL_PIXELTYPE_ARRAYF16 = 10;
    SDL_PIXELTYPE_ARRAYF32 = 11;
    SDL_PIXELTYPE_INDEX2 = 12;
};

pub const SDL_BitmapOrder := enum open u32 {
    SDL_BITMAPORDER_NONE = 0;
    SDL_BITMAPORDER_4321 = 1;
    SDL_BITMAPORDER_1234 = 2;
};

pub const SDL_PackedOrder := enum open u32 {
    SDL_PACKEDORDER_NONE = 0;
    SDL_PACKEDORDER_XRGB = 1;
    SDL_PACKEDORDER_RGBX = 2;
    SDL_PACKEDORDER_ARGB = 3;
    SDL_PACKEDORDER_RGBA = 4;
    SDL_PACKEDORDER_XBGR = 5;
    SDL_PACKEDORDER_BGRX = 6;
    SDL_PACKEDORDER_ABGR = 7;
    SDL_PACKEDORDER_BGRA = 8;
};

pub const SDL_ArrayOrder := enum open u32 {
    SDL_ARRAYORDER_NONE = 0;
    SDL_ARRAYORDER_RGB = 1;
    SDL_ARRAYORDER_RGBA = 2;
    SDL_ARRAYORDER_ARGB = 3;
    SDL_ARRAYORDER_BGR = 4;
    SDL_ARRAYORDER_BGRA = 5;
    SDL_ARRAYORDER_ABGR = 6;
};

pub const SDL_PackedLayout := enum open u32 {
    SDL_PACKEDLAYOUT_NONE = 0;
    SDL_PACKEDLAYOUT_332 = 1;
    SDL_PACKEDLAYOUT_4444 = 2;
    SDL_PACKEDLAYOUT_1555 = 3;
    SDL_PACKEDLAYOUT_5551 = 4;
    SDL_PACKEDLAYOUT_565 = 5;
    SDL_PACKEDLAYOUT_8888 = 6;
    SDL_PACKEDLAYOUT_2101010 = 7;
    SDL_PACKEDLAYOUT_1010102 = 8;
};

pub const SDL_PixelFormat := enum open u32 {
    SDL_PIXELFORMAT_UNKNOWN = 0;
    SDL_PIXELFORMAT_INDEX1LSB = 286261504;
    SDL_PIXELFORMAT_INDEX1MSB = 287310080;
    SDL_PIXELFORMAT_INDEX2LSB = 470811136;
    SDL_PIXELFORMAT_INDEX2MSB = 471859712;
    SDL_PIXELFORMAT_INDEX4LSB = 303039488;
    SDL_PIXELFORMAT_INDEX4MSB = 304088064;
    SDL_PIXELFORMAT_INDEX8 = 318769153;
    SDL_PIXELFORMAT_RGB332 = 336660481;
    SDL_PIXELFORMAT_XRGB4444 = 353504258;
    SDL_PIXELFORMAT_XBGR4444 = 357698562;
    SDL_PIXELFORMAT_XRGB1555 = 353570562;
    SDL_PIXELFORMAT_XBGR1555 = 357764866;
    SDL_PIXELFORMAT_ARGB4444 = 355602434;
    SDL_PIXELFORMAT_RGBA4444 = 356651010;
    SDL_PIXELFORMAT_ABGR4444 = 359796738;
    SDL_PIXELFORMAT_BGRA4444 = 360845314;
    SDL_PIXELFORMAT_ARGB1555 = 355667970;
    SDL_PIXELFORMAT_RGBA5551 = 356782082;
    SDL_PIXELFORMAT_ABGR1555 = 359862274;
    SDL_PIXELFORMAT_BGRA5551 = 360976386;
    SDL_PIXELFORMAT_RGB565 = 353701890;
    SDL_PIXELFORMAT_BGR565 = 357896194;
    SDL_PIXELFORMAT_RGB24 = 386930691;
    SDL_PIXELFORMAT_BGR24 = 390076419;
    SDL_PIXELFORMAT_XRGB8888 = 370546692;
    SDL_PIXELFORMAT_RGBX8888 = 371595268;
    SDL_PIXELFORMAT_XBGR8888 = 374740996;
    SDL_PIXELFORMAT_BGRX8888 = 375789572;
    SDL_PIXELFORMAT_ARGB8888 = 372645892;
    SDL_PIXELFORMAT_RGBA8888 = 373694468;
    SDL_PIXELFORMAT_ABGR8888 = 376840196;
    SDL_PIXELFORMAT_BGRA8888 = 377888772;
    SDL_PIXELFORMAT_XRGB2101010 = 370614276;
    SDL_PIXELFORMAT_XBGR2101010 = 374808580;
    SDL_PIXELFORMAT_ARGB2101010 = 372711428;
    SDL_PIXELFORMAT_ABGR2101010 = 376905732;
    SDL_PIXELFORMAT_RGB48 = 403714054;
    SDL_PIXELFORMAT_BGR48 = 406859782;
    SDL_PIXELFORMAT_RGBA64 = 404766728;
    SDL_PIXELFORMAT_ARGB64 = 405815304;
    SDL_PIXELFORMAT_BGRA64 = 407912456;
    SDL_PIXELFORMAT_ABGR64 = 408961032;
    SDL_PIXELFORMAT_RGB48_FLOAT = 437268486;
    SDL_PIXELFORMAT_BGR48_FLOAT = 440414214;
    SDL_PIXELFORMAT_RGBA64_FLOAT = 438321160;
    SDL_PIXELFORMAT_ARGB64_FLOAT = 439369736;
    SDL_PIXELFORMAT_BGRA64_FLOAT = 441466888;
    SDL_PIXELFORMAT_ABGR64_FLOAT = 442515464;
    SDL_PIXELFORMAT_RGB96_FLOAT = 454057996;
    SDL_PIXELFORMAT_BGR96_FLOAT = 457203724;
    SDL_PIXELFORMAT_RGBA128_FLOAT = 455114768;
    SDL_PIXELFORMAT_ARGB128_FLOAT = 456163344;
    SDL_PIXELFORMAT_BGRA128_FLOAT = 458260496;
    SDL_PIXELFORMAT_ABGR128_FLOAT = 459309072;
    SDL_PIXELFORMAT_YV12 = 842094169;
    SDL_PIXELFORMAT_IYUV = 1448433993;
    SDL_PIXELFORMAT_YUY2 = 844715353;
    SDL_PIXELFORMAT_UYVY = 1498831189;
    SDL_PIXELFORMAT_YVYU = 1431918169;
    SDL_PIXELFORMAT_NV12 = 842094158;
    SDL_PIXELFORMAT_NV21 = 825382478;
    SDL_PIXELFORMAT_I444 = 875836489;
    SDL_PIXELFORMAT_P010 = 808530000;
    SDL_PIXELFORMAT_I0FL = 1279668297;
    SDL_PIXELFORMAT_I4FL = 1279669321;
    SDL_PIXELFORMAT_EXTERNAL_OES = 542328143;
    SDL_PIXELFORMAT_MJPG = 1196444237;
};
pub const SDL_PixelFormat.SDL_PIXELFORMAT_RGBA32: SDL_PixelFormat = .SDL_PIXELFORMAT_ABGR8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_ARGB32: SDL_PixelFormat = .SDL_PIXELFORMAT_BGRA8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_BGRA32: SDL_PixelFormat = .SDL_PIXELFORMAT_ARGB8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_ABGR32: SDL_PixelFormat = .SDL_PIXELFORMAT_RGBA8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_RGBX32: SDL_PixelFormat = .SDL_PIXELFORMAT_XBGR8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_XRGB32: SDL_PixelFormat = .SDL_PIXELFORMAT_BGRX8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_BGRX32: SDL_PixelFormat = .SDL_PIXELFORMAT_XRGB8888;
pub const SDL_PixelFormat.SDL_PIXELFORMAT_XBGR32: SDL_PixelFormat = .SDL_PIXELFORMAT_RGBX8888;

pub const SDL_ColorType := enum open u32 {
    SDL_COLOR_TYPE_UNKNOWN = 0;
    SDL_COLOR_TYPE_RGB = 1;
    SDL_COLOR_TYPE_YCBCR = 2;
};

pub const SDL_ColorRange := enum open u32 {
    SDL_COLOR_RANGE_UNKNOWN = 0;
    SDL_COLOR_RANGE_LIMITED = 1;
    SDL_COLOR_RANGE_FULL = 2;
};

pub const SDL_ColorPrimaries := enum open u32 {
    SDL_COLOR_PRIMARIES_UNKNOWN = 0;
    SDL_COLOR_PRIMARIES_BT709 = 1;
    SDL_COLOR_PRIMARIES_UNSPECIFIED = 2;
    SDL_COLOR_PRIMARIES_BT470M = 4;
    SDL_COLOR_PRIMARIES_BT470BG = 5;
    SDL_COLOR_PRIMARIES_BT601 = 6;
    SDL_COLOR_PRIMARIES_SMPTE240 = 7;
    SDL_COLOR_PRIMARIES_GENERIC_FILM = 8;
    SDL_COLOR_PRIMARIES_BT2020 = 9;
    SDL_COLOR_PRIMARIES_XYZ = 10;
    SDL_COLOR_PRIMARIES_SMPTE431 = 11;
    SDL_COLOR_PRIMARIES_SMPTE432 = 12;
    SDL_COLOR_PRIMARIES_EBU3213 = 22;
    SDL_COLOR_PRIMARIES_CUSTOM = 31;
};

pub const SDL_TransferCharacteristics := enum open u32 {
    SDL_TRANSFER_CHARACTERISTICS_UNKNOWN = 0;
    SDL_TRANSFER_CHARACTERISTICS_BT709 = 1;
    SDL_TRANSFER_CHARACTERISTICS_UNSPECIFIED = 2;
    SDL_TRANSFER_CHARACTERISTICS_GAMMA22 = 4;
    SDL_TRANSFER_CHARACTERISTICS_GAMMA28 = 5;
    SDL_TRANSFER_CHARACTERISTICS_BT601 = 6;
    SDL_TRANSFER_CHARACTERISTICS_SMPTE240 = 7;
    SDL_TRANSFER_CHARACTERISTICS_LINEAR = 8;
    SDL_TRANSFER_CHARACTERISTICS_LOG100 = 9;
    SDL_TRANSFER_CHARACTERISTICS_LOG100_SQRT10 = 10;
    SDL_TRANSFER_CHARACTERISTICS_IEC61966 = 11;
    SDL_TRANSFER_CHARACTERISTICS_BT1361 = 12;
    SDL_TRANSFER_CHARACTERISTICS_SRGB = 13;
    SDL_TRANSFER_CHARACTERISTICS_BT2020_10BIT = 14;
    SDL_TRANSFER_CHARACTERISTICS_BT2020_12BIT = 15;
    SDL_TRANSFER_CHARACTERISTICS_PQ = 16;
    SDL_TRANSFER_CHARACTERISTICS_SMPTE428 = 17;
    SDL_TRANSFER_CHARACTERISTICS_HLG = 18;
    SDL_TRANSFER_CHARACTERISTICS_CUSTOM = 31;
};

pub const SDL_MatrixCoefficients := enum open u32 {
    SDL_MATRIX_COEFFICIENTS_IDENTITY = 0;
    SDL_MATRIX_COEFFICIENTS_BT709 = 1;
    SDL_MATRIX_COEFFICIENTS_UNSPECIFIED = 2;
    SDL_MATRIX_COEFFICIENTS_FCC = 4;
    SDL_MATRIX_COEFFICIENTS_BT470BG = 5;
    SDL_MATRIX_COEFFICIENTS_BT601 = 6;
    SDL_MATRIX_COEFFICIENTS_SMPTE240 = 7;
    SDL_MATRIX_COEFFICIENTS_YCGCO = 8;
    SDL_MATRIX_COEFFICIENTS_BT2020_NCL = 9;
    SDL_MATRIX_COEFFICIENTS_BT2020_CL = 10;
    SDL_MATRIX_COEFFICIENTS_SMPTE2085 = 11;
    SDL_MATRIX_COEFFICIENTS_CHROMA_DERIVED_NCL = 12;
    SDL_MATRIX_COEFFICIENTS_CHROMA_DERIVED_CL = 13;
    SDL_MATRIX_COEFFICIENTS_ICTCP = 14;
    SDL_MATRIX_COEFFICIENTS_CUSTOM = 31;
};

pub const SDL_ChromaLocation := enum open u32 {
    SDL_CHROMA_LOCATION_NONE = 0;
    SDL_CHROMA_LOCATION_LEFT = 1;
    SDL_CHROMA_LOCATION_CENTER = 2;
    SDL_CHROMA_LOCATION_TOPLEFT = 3;
};

pub const SDL_Colorspace := enum open u32 {
    SDL_COLORSPACE_UNKNOWN = 0;
    SDL_COLORSPACE_SRGB = 301991328;
    SDL_COLORSPACE_SRGB_LINEAR = 301991168;
    SDL_COLORSPACE_HDR10 = 301999616;
    SDL_COLORSPACE_JPEG = 570426566;
    SDL_COLORSPACE_BT601_LIMITED = 554703046;
    SDL_COLORSPACE_BT601_FULL = 571480262;
    SDL_COLORSPACE_BT709_LIMITED = 554697761;
    SDL_COLORSPACE_BT709_FULL = 571474977;
    SDL_COLORSPACE_BT2020_LIMITED = 554706441;
    SDL_COLORSPACE_BT2020_FULL = 571483657;
};
pub const SDL_Colorspace.SDL_COLORSPACE_RGB_DEFAULT: SDL_Colorspace = .SDL_COLORSPACE_SRGB;
pub const SDL_Colorspace.SDL_COLORSPACE_YUV_DEFAULT: SDL_Colorspace = .SDL_COLORSPACE_BT601_LIMITED;

@c_layout
pub const SDL_Color := struct {
    r: Uint8 = 0;
    g: Uint8 = 0;
    b: Uint8 = 0;
    a: Uint8 = 0;
};

@c_layout
pub const SDL_FColor := struct {
    r: c_float = 0.0;
    g: c_float = 0.0;
    b: c_float = 0.0;
    a: c_float = 0.0;
};

@c_layout
pub const SDL_Palette := struct {
    ncolors: c_int = 0;
    colors: ?*mut SDL_Color = .none;
    version: Uint32 = 0;
    refcount: c_int = 0;
};

@c_layout
pub const SDL_PixelFormatDetails := struct {
    format: SDL_PixelFormat = .SDL_PIXELFORMAT_UNKNOWN;
    bits_per_pixel: Uint8 = 0;
    bytes_per_pixel: Uint8 = 0;
    padding: u8[2] = .{};
    Rmask: Uint32 = 0;
    Gmask: Uint32 = 0;
    Bmask: Uint32 = 0;
    Amask: Uint32 = 0;
    Rbits: Uint8 = 0;
    Gbits: Uint8 = 0;
    Bbits: Uint8 = 0;
    Abits: Uint8 = 0;
    Rshift: Uint8 = 0;
    Gshift: Uint8 = 0;
    Bshift: Uint8 = 0;
    Ashift: Uint8 = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetPixelFormatName: fn(format: SDL_PixelFormat) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetMasksForPixelFormat: fn(
    format: SDL_PixelFormat,
    bpp: ?*mut c_int,
    Rmask: ?*mut Uint32,
    Gmask: ?*mut Uint32,
    Bmask: ?*mut Uint32,
    Amask: ?*mut Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPixelFormatForMasks: fn(
    bpp: c_int,
    Rmask: Uint32,
    Gmask: Uint32,
    Bmask: Uint32,
    Amask: Uint32,
) -> SDL_PixelFormat;

@c_import(.{ library = "sdl" })
pub const SDL_GetPixelFormatDetails: fn(format: SDL_PixelFormat) -> ?*SDL_PixelFormatDetails;

@c_import(.{ library = "sdl" })
pub const SDL_CreatePalette: fn(ncolors: c_int) -> ?*mut SDL_Palette;

@c_import(.{ library = "sdl" })
pub const SDL_SetPaletteColors: fn(
    palette: ?*mut SDL_Palette,
    colors: ?*SDL_Color,
    firstcolor: c_int,
    ncolors: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyPalette: fn(palette: ?*mut SDL_Palette);

@c_import(.{ library = "sdl" })
pub const SDL_MapRGB: fn(
    format: ?*SDL_PixelFormatDetails,
    palette: ?*SDL_Palette,
    r: Uint8,
    g: Uint8,
    b: Uint8,
) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_MapRGBA: fn(
    format: ?*SDL_PixelFormatDetails,
    palette: ?*SDL_Palette,
    r: Uint8,
    g: Uint8,
    b: Uint8,
    a: Uint8,
) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetRGB: fn(
    pixelvalue: Uint32,
    format: ?*SDL_PixelFormatDetails,
    palette: ?*SDL_Palette,
    r: ?*mut u8,
    g: ?*mut u8,
    b: ?*mut u8,
);

@c_import(.{ library = "sdl" })
pub const SDL_GetRGBA: fn(
    pixelvalue: Uint32,
    format: ?*SDL_PixelFormatDetails,
    palette: ?*SDL_Palette,
    r: ?*mut u8,
    g: ?*mut u8,
    b: ?*mut u8,
    a: ?*mut u8,
);

pub const SDL_SurfaceFlags := Uint32;
pub const SDL_SURFACE_PREALLOCATED: c_uint = 1;
pub const SDL_SURFACE_LOCK_NEEDED: c_uint = 2;
pub const SDL_SURFACE_LOCKED: c_uint = 4;
pub const SDL_SURFACE_SIMD_ALIGNED: c_uint = 8;

pub const SDL_ScaleMode := enum open s32 {
    SDL_SCALEMODE_INVALID = -1;
    SDL_SCALEMODE_NEAREST = 0;
    SDL_SCALEMODE_LINEAR = 1;
    SDL_SCALEMODE_PIXELART = 2;
};

pub const SDL_FlipMode := enum open u32 {
    SDL_FLIP_NONE = 0;
    SDL_FLIP_HORIZONTAL = 1;
    SDL_FLIP_VERTICAL = 2;
    SDL_FLIP_HORIZONTAL_AND_VERTICAL = 3;
};

@c_layout
pub const SDL_Surface := struct {
    flags: SDL_SurfaceFlags = 0;
    format: SDL_PixelFormat = .SDL_PIXELFORMAT_UNKNOWN;
    w: c_int = 0;
    h: c_int = 0;
    pitch: c_int = 0;
    pixels: ?*mut u8 = .none;
    refcount: c_int = 0;
    reserved: ?*mut u8 = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_CreateSurface: fn(width: c_int, height: c_int, format: SDL_PixelFormat) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_CreateSurfaceFrom: fn(
    width: c_int,
    height: c_int,
    format: SDL_PixelFormat,
    pixels: ?*mut u8,
    pitch: c_int,
) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_DestroySurface: fn(surface: ?*mut SDL_Surface);

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceProperties: fn(surface: ?*mut SDL_Surface) -> SDL_PropertiesID;

pub const SDL_PROP_SURFACE_SDR_WHITE_POINT_FLOAT: *u8 = "SDL.surface.SDR_white_point";
pub const SDL_PROP_SURFACE_HDR_HEADROOM_FLOAT: *u8 = "SDL.surface.HDR_headroom";
pub const SDL_PROP_SURFACE_TONEMAP_OPERATOR_STRING: *u8 = "SDL.surface.tonemap";
pub const SDL_PROP_SURFACE_HOTSPOT_X_NUMBER: *u8 = "SDL.surface.hotspot.x";
pub const SDL_PROP_SURFACE_HOTSPOT_Y_NUMBER: *u8 = "SDL.surface.hotspot.y";
pub const SDL_PROP_SURFACE_ROTATION_FLOAT: *u8 = "SDL.surface.rotation";

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceColorspace: fn(surface: ?*mut SDL_Surface, colorspace: SDL_Colorspace) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceColorspace: fn(surface: ?*mut SDL_Surface) -> SDL_Colorspace;

@c_import(.{ library = "sdl" })
pub const SDL_CreateSurfacePalette: fn(surface: ?*mut SDL_Surface) -> ?*mut SDL_Palette;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfacePalette: fn(surface: ?*mut SDL_Surface, palette: ?*mut SDL_Palette) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfacePalette: fn(surface: ?*mut SDL_Surface) -> ?*mut SDL_Palette;

@c_import(.{ library = "sdl" })
pub const SDL_AddSurfaceAlternateImage: fn(surface: ?*mut SDL_Surface, image: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SurfaceHasAlternateImages: fn(surface: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceImages: fn(surface: ?*mut SDL_Surface, count: ?*mut c_int) -> ?*mut ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveSurfaceAlternateImages: fn(surface: ?*mut SDL_Surface);

@c_import(.{ library = "sdl" })
pub const SDL_LockSurface: fn(surface: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockSurface: fn(surface: ?*mut SDL_Surface);

@c_import(.{ library = "sdl" })
pub const SDL_LoadSurface_IO: fn(src: ?*mut SDL_IOStream, closeio: b8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_LoadSurface: fn(file: ?*u8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_LoadBMP_IO: fn(src: ?*mut SDL_IOStream, closeio: b8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_LoadBMP: fn(file: ?*u8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_SaveBMP_IO: fn(surface: ?*mut SDL_Surface, dst: ?*mut SDL_IOStream, closeio: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SaveBMP: fn(surface: ?*mut SDL_Surface, file: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadPNG_IO: fn(src: ?*mut SDL_IOStream, closeio: b8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_LoadPNG: fn(file: ?*u8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_SavePNG_IO: fn(surface: ?*mut SDL_Surface, dst: ?*mut SDL_IOStream, closeio: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SavePNG: fn(surface: ?*mut SDL_Surface, file: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LoadJPG_IO: fn(src: ?*mut SDL_IOStream, closeio: b8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_LoadJPG: fn(file: ?*u8) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceRLE: fn(surface: ?*mut SDL_Surface, enabled: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SurfaceHasRLE: fn(surface: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceColorKey: fn(surface: ?*mut SDL_Surface, enabled: b8, key: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SurfaceHasColorKey: fn(surface: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceColorKey: fn(surface: ?*mut SDL_Surface, key: ?*mut Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceColorMod: fn(surface: ?*mut SDL_Surface, r: Uint8, g: Uint8, b: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceColorMod: fn(surface: ?*mut SDL_Surface, r: ?*mut u8, g: ?*mut u8, b: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceAlphaMod: fn(surface: ?*mut SDL_Surface, alpha: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceAlphaMod: fn(surface: ?*mut SDL_Surface, alpha: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceBlendMode: fn(surface: ?*mut SDL_Surface, blendMode: SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceBlendMode: fn(surface: ?*mut SDL_Surface, blendMode: ?*mut SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetSurfaceClipRect: fn(surface: ?*mut SDL_Surface, rect: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSurfaceClipRect: fn(surface: ?*mut SDL_Surface, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_FlipSurface: fn(surface: ?*mut SDL_Surface, flip: SDL_FlipMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RotateSurface: fn(surface: ?*mut SDL_Surface, angle: c_float) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_DuplicateSurface: fn(surface: ?*mut SDL_Surface) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_ScaleSurface: fn(
    surface: ?*mut SDL_Surface,
    width: c_int,
    height: c_int,
    scaleMode: SDL_ScaleMode,
) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertSurface: fn(surface: ?*mut SDL_Surface, format: SDL_PixelFormat) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertSurfaceAndColorspace: fn(
    surface: ?*mut SDL_Surface,
    format: SDL_PixelFormat,
    palette: ?*mut SDL_Palette,
    colorspace: SDL_Colorspace,
    props: SDL_PropertiesID,
) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertPixels: fn(
    width: c_int,
    height: c_int,
    src_format: SDL_PixelFormat,
    src: ?*u8,
    src_pitch: c_int,
    dst_format: SDL_PixelFormat,
    dst: ?*mut u8,
    dst_pitch: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertPixelsAndColorspace: fn(
    width: c_int,
    height: c_int,
    src_format: SDL_PixelFormat,
    src_colorspace: SDL_Colorspace,
    src_properties: SDL_PropertiesID,
    src: ?*u8,
    src_pitch: c_int,
    dst_format: SDL_PixelFormat,
    dst_colorspace: SDL_Colorspace,
    dst_properties: SDL_PropertiesID,
    dst: ?*mut u8,
    dst_pitch: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PremultiplyAlpha: fn(
    width: c_int,
    height: c_int,
    src_format: SDL_PixelFormat,
    src: ?*u8,
    src_pitch: c_int,
    dst_format: SDL_PixelFormat,
    dst: ?*mut u8,
    dst_pitch: c_int,
    linear: b8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PremultiplySurfaceAlpha: fn(surface: ?*mut SDL_Surface, linear: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearSurface: fn(surface: ?*mut SDL_Surface, r: c_float, g: c_float, b: c_float, a: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_FillSurfaceRect: fn(dst: ?*mut SDL_Surface, rect: ?*SDL_Rect, color: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_FillSurfaceRects: fn(dst: ?*mut SDL_Surface, rects: ?*SDL_Rect, count: c_int, color: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurface: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurfaceUnchecked: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurfaceScaled: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
    scaleMode: SDL_ScaleMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurfaceUncheckedScaled: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
    scaleMode: SDL_ScaleMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StretchSurface: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
    scaleMode: SDL_ScaleMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurfaceTiled: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurfaceTiledWithScale: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    scale: c_float,
    scaleMode: SDL_ScaleMode,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_BlitSurface9Grid: fn(
    src: ?*mut SDL_Surface,
    srcrect: ?*SDL_Rect,
    left_width: c_int,
    right_width: c_int,
    top_height: c_int,
    bottom_height: c_int,
    scale: c_float,
    scaleMode: SDL_ScaleMode,
    dst: ?*mut SDL_Surface,
    dstrect: ?*SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_MapSurfaceRGB: fn(surface: ?*mut SDL_Surface, r: Uint8, g: Uint8, b: Uint8) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_MapSurfaceRGBA: fn(surface: ?*mut SDL_Surface, r: Uint8, g: Uint8, b: Uint8, a: Uint8) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_ReadSurfacePixel: fn(
    surface: ?*mut SDL_Surface,
    x: c_int,
    y: c_int,
    r: ?*mut u8,
    g: ?*mut u8,
    b: ?*mut u8,
    a: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadSurfacePixelFloat: fn(
    surface: ?*mut SDL_Surface,
    x: c_int,
    y: c_int,
    r: ?*mut c_float,
    g: ?*mut c_float,
    b: ?*mut c_float,
    a: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteSurfacePixel: fn(
    surface: ?*mut SDL_Surface,
    x: c_int,
    y: c_int,
    r: Uint8,
    g: Uint8,
    b: Uint8,
    a: Uint8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteSurfacePixelFloat: fn(
    surface: ?*mut SDL_Surface,
    x: c_int,
    y: c_int,
    r: c_float,
    g: c_float,
    b: c_float,
    a: c_float,
) -> b8;

@c_layout
pub const SDL_Point := struct {
    x: c_int = 0;
    y: c_int = 0;
};

@c_layout
pub const SDL_FPoint := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
};

@c_layout
pub const SDL_Rect := struct {
    x: c_int = 0;
    y: c_int = 0;
    w: c_int = 0;
    h: c_int = 0;
};

@c_layout
pub const SDL_FRect := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
    w: c_float = 0.0;
    h: c_float = 0.0;
};

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectToFRect" })
pub const SDL_RectToFRect: fn(rect: ?*SDL_Rect, frect: ?*mut SDL_FRect);

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_PointInRect" })
pub const SDL_PointInRect: fn(p: ?*SDL_Point, r: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectEmpty" })
pub const SDL_RectEmpty: fn(r: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectsEqual" })
pub const SDL_RectsEqual: fn(a: ?*SDL_Rect, b: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasRectIntersection: fn(A: ?*SDL_Rect, B: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectIntersection: fn(A: ?*SDL_Rect, B: ?*SDL_Rect, result: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectUnion: fn(A: ?*SDL_Rect, B: ?*SDL_Rect, result: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectEnclosingPoints: fn(
    points: ?*SDL_Point,
    count: c_int,
    clip: ?*SDL_Rect,
    result: ?*mut SDL_Rect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectAndLineIntersection: fn(
    rect: ?*SDL_Rect,
    X1: ?*mut c_int,
    Y1: ?*mut c_int,
    X2: ?*mut c_int,
    Y2: ?*mut c_int,
) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_PointInRectFloat" })
pub const SDL_PointInRectFloat: fn(p: ?*SDL_FPoint, r: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectEmptyFloat" })
pub const SDL_RectEmptyFloat: fn(r: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectsEqualEpsilon" })
pub const SDL_RectsEqualEpsilon: fn(a: ?*SDL_FRect, b: ?*SDL_FRect, epsilon: c_float) -> b8;

@c_import(.{ library = "sdl", symbol = "nya_inline_SDL_RectsEqualFloat" })
pub const SDL_RectsEqualFloat: fn(a: ?*SDL_FRect, b: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasRectIntersectionFloat: fn(A: ?*SDL_FRect, B: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectIntersectionFloat: fn(A: ?*SDL_FRect, B: ?*SDL_FRect, result: ?*mut SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectUnionFloat: fn(A: ?*SDL_FRect, B: ?*SDL_FRect, result: ?*mut SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectEnclosingPointsFloat: fn(
    points: ?*SDL_FPoint,
    count: c_int,
    clip: ?*SDL_FRect,
    result: ?*mut SDL_FRect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRectAndLineIntersectionFloat: fn(
    rect: ?*SDL_FRect,
    X1: ?*mut c_float,
    Y1: ?*mut c_float,
    X2: ?*mut c_float,
    Y2: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetClipboardText: fn(text: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetClipboardText: fn() -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_HasClipboardText: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetPrimarySelectionText: fn(text: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPrimarySelectionText: fn() -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_HasPrimarySelectionText: fn() -> b8;

pub const SDL_ClipboardDataCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*mut u64) -> ?*u8);
pub const SDL_ClipboardCleanupCallback := ?c_fn(fn(argument_0: ?*mut u8));

@c_import(.{ library = "sdl" })
pub const SDL_SetClipboardData: fn(
    callback: SDL_ClipboardDataCallback,
    cleanup: SDL_ClipboardCleanupCallback,
    userdata: ?*mut u8,
    mime_types: ?*?*u8,
    num_mime_types: u64,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearClipboardData: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetClipboardData: fn(mime_type: ?*u8, size: ?*mut u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_HasClipboardData: fn(mime_type: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetClipboardMimeTypes: fn(num_mime_types: ?*mut u64) -> ?*mut ?*mut u8;

pub const SDL_CACHELINE_SIZE: c_int = 128;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumLogicalCPUCores: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetCPUCacheLineSize: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_HasAltiVec: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasMMX: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSSE: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSSE2: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSSE3: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSSE41: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSSE42: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasAVX: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasAVX2: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasAVX512F: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasARMSIMD: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasNEON: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasSVE2: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasLSX: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasLASX: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSystemRAM: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetSIMDAlignment: fn() -> u64;

@c_import(.{ library = "sdl" })
pub const SDL_GetSystemPageSize: fn() -> c_int;

@c_layout
pub const SDL_DialogFileFilter := struct {
    name: ?*u8 = .none;
    pattern: ?*u8 = .none;
};

pub const SDL_DialogFileCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*?*u8, argument_2: c_int));

@c_import(.{ library = "sdl" })
pub const SDL_ShowOpenFileDialog: fn(
    callback: SDL_DialogFileCallback,
    userdata: ?*mut u8,
    window: ?*mut SDL_Window,
    filters: ?*SDL_DialogFileFilter,
    nfilters: c_int,
    default_location: ?*u8,
    allow_many: b8,
);

@c_import(.{ library = "sdl" })
pub const SDL_ShowSaveFileDialog: fn(
    callback: SDL_DialogFileCallback,
    userdata: ?*mut u8,
    window: ?*mut SDL_Window,
    filters: ?*SDL_DialogFileFilter,
    nfilters: c_int,
    default_location: ?*u8,
);

@c_import(.{ library = "sdl" })
pub const SDL_ShowOpenFolderDialog: fn(
    callback: SDL_DialogFileCallback,
    userdata: ?*mut u8,
    window: ?*mut SDL_Window,
    default_location: ?*u8,
    allow_many: b8,
);

pub const SDL_FileDialogType := enum open u32 {
    SDL_FILEDIALOG_OPENFILE = 0;
    SDL_FILEDIALOG_SAVEFILE = 1;
    SDL_FILEDIALOG_OPENFOLDER = 2;
};

@c_import(.{ library = "sdl" })
pub const SDL_ShowFileDialogWithProperties: fn(
    type: SDL_FileDialogType,
    callback: SDL_DialogFileCallback,
    userdata: ?*mut u8,
    props: SDL_PropertiesID,
);

pub const SDL_PROP_FILE_DIALOG_FILTERS_POINTER: *u8 = "SDL.filedialog.filters";
pub const SDL_PROP_FILE_DIALOG_NFILTERS_NUMBER: *u8 = "SDL.filedialog.nfilters";
pub const SDL_PROP_FILE_DIALOG_WINDOW_POINTER: *u8 = "SDL.filedialog.window";
pub const SDL_PROP_FILE_DIALOG_LOCATION_STRING: *u8 = "SDL.filedialog.location";
pub const SDL_PROP_FILE_DIALOG_MANY_BOOLEAN: *u8 = "SDL.filedialog.many";
pub const SDL_PROP_FILE_DIALOG_TITLE_STRING: *u8 = "SDL.filedialog.title";
pub const SDL_PROP_FILE_DIALOG_ACCEPT_STRING: *u8 = "SDL.filedialog.accept";
pub const SDL_PROP_FILE_DIALOG_CANCEL_STRING: *u8 = "SDL.filedialog.cancel";
pub const SDL_DisplayID := Uint32;
pub const SDL_WindowID := Uint32;
pub const SDL_PROP_GLOBAL_VIDEO_WAYLAND_WL_DISPLAY_POINTER: *u8 = "SDL.video.wayland.wl_display";
pub const SDL_PROP_GLOBAL_VIDEO_WAYLAND_SESSION_ID_STRING: *u8 = "SDL.video.wayland.session_id";

pub const SDL_SystemTheme := enum open u32 {
    SDL_SYSTEM_THEME_UNKNOWN = 0;
    SDL_SYSTEM_THEME_LIGHT = 1;
    SDL_SYSTEM_THEME_DARK = 2;
};

@opaque
pub const SDL_DisplayModeData := struct {};

@c_layout
pub const SDL_DisplayMode := struct {
    displayID: SDL_DisplayID = 0;
    format: SDL_PixelFormat = .SDL_PIXELFORMAT_UNKNOWN;
    w: c_int = 0;
    h: c_int = 0;
    pixel_density: c_float = 0.0;
    refresh_rate: c_float = 0.0;
    refresh_rate_numerator: c_int = 0;
    refresh_rate_denominator: c_int = 0;
    internal: ?*mut SDL_DisplayModeData = .none;
};

pub const SDL_DisplayOrientation := enum open u32 {
    SDL_ORIENTATION_UNKNOWN = 0;
    SDL_ORIENTATION_LANDSCAPE = 1;
    SDL_ORIENTATION_LANDSCAPE_FLIPPED = 2;
    SDL_ORIENTATION_PORTRAIT = 3;
    SDL_ORIENTATION_PORTRAIT_FLIPPED = 4;
};

@opaque
pub const SDL_Window := struct {};

pub const SDL_WindowFlags := Uint64;
pub const SDL_WINDOW_FULLSCREEN: u64 = 1;
pub const SDL_WINDOW_OPENGL: u64 = 2;
pub const SDL_WINDOW_OCCLUDED: u64 = 4;
pub const SDL_WINDOW_HIDDEN: u64 = 8;
pub const SDL_WINDOW_BORDERLESS: u64 = 16;
pub const SDL_WINDOW_RESIZABLE: u64 = 32;
pub const SDL_WINDOW_MINIMIZED: u64 = 64;
pub const SDL_WINDOW_MAXIMIZED: u64 = 128;
pub const SDL_WINDOW_MOUSE_GRABBED: u64 = 256;
pub const SDL_WINDOW_INPUT_FOCUS: u64 = 512;
pub const SDL_WINDOW_MOUSE_FOCUS: u64 = 1024;
pub const SDL_WINDOW_EXTERNAL: u64 = 2048;
pub const SDL_WINDOW_MODAL: u64 = 4096;
pub const SDL_WINDOW_HIGH_PIXEL_DENSITY: u64 = 8192;
pub const SDL_WINDOW_MOUSE_CAPTURE: u64 = 16384;
pub const SDL_WINDOW_MOUSE_RELATIVE_MODE: u64 = 32768;
pub const SDL_WINDOW_ALWAYS_ON_TOP: u64 = 65536;
pub const SDL_WINDOW_UTILITY: u64 = 131072;
pub const SDL_WINDOW_TOOLTIP: u64 = 262144;
pub const SDL_WINDOW_POPUP_MENU: u64 = 524288;
pub const SDL_WINDOW_KEYBOARD_GRABBED: u64 = 1048576;
pub const SDL_WINDOW_FILL_DOCUMENT: u64 = 2097152;
pub const SDL_WINDOW_VULKAN: u64 = 268435456;
pub const SDL_WINDOW_METAL: u64 = 536870912;
pub const SDL_WINDOW_TRANSPARENT: u64 = 1073741824;
pub const SDL_WINDOW_NOT_FOCUSABLE: u64 = 2147483648;
pub const SDL_WINDOWPOS_UNDEFINED_MASK: c_uint = 536805376;
pub const SDL_WINDOWPOS_UNDEFINED: c_uint = 536805376;
pub const SDL_WINDOWPOS_CENTERED_MASK: c_uint = 805240832;
pub const SDL_WINDOWPOS_CENTERED: c_uint = 805240832;

pub const SDL_FlashOperation := enum open u32 {
    SDL_FLASH_CANCEL = 0;
    SDL_FLASH_BRIEFLY = 1;
    SDL_FLASH_UNTIL_FOCUSED = 2;
};

pub const SDL_ProgressState := enum open s32 {
    SDL_PROGRESS_STATE_INVALID = -1;
    SDL_PROGRESS_STATE_NONE = 0;
    SDL_PROGRESS_STATE_INDETERMINATE = 1;
    SDL_PROGRESS_STATE_NORMAL = 2;
    SDL_PROGRESS_STATE_PAUSED = 3;
    SDL_PROGRESS_STATE_ERROR = 4;
};

@opaque
pub const SDL_GLContextState := struct {};

pub const SDL_GLContext := ?*mut SDL_GLContextState;
pub const SDL_EGLDisplay := ?*mut u8;
pub const SDL_EGLConfig := ?*mut u8;
pub const SDL_EGLSurface := ?*mut u8;
pub const SDL_EGLAttrib := s64;
pub const SDL_EGLint := c_int;
pub const SDL_EGLAttribArrayCallback := ?c_fn(fn(argument_0: ?*mut u8) -> ?*mut SDL_EGLAttrib);
pub const SDL_EGLIntArrayCallback := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: SDL_EGLDisplay, argument_2: SDL_EGLConfig) -> ?*mut SDL_EGLint,
);

pub const SDL_GLAttr := enum open u32 {
    SDL_GL_RED_SIZE = 0;
    SDL_GL_GREEN_SIZE = 1;
    SDL_GL_BLUE_SIZE = 2;
    SDL_GL_ALPHA_SIZE = 3;
    SDL_GL_BUFFER_SIZE = 4;
    SDL_GL_DOUBLEBUFFER = 5;
    SDL_GL_DEPTH_SIZE = 6;
    SDL_GL_STENCIL_SIZE = 7;
    SDL_GL_ACCUM_RED_SIZE = 8;
    SDL_GL_ACCUM_GREEN_SIZE = 9;
    SDL_GL_ACCUM_BLUE_SIZE = 10;
    SDL_GL_ACCUM_ALPHA_SIZE = 11;
    SDL_GL_STEREO = 12;
    SDL_GL_MULTISAMPLEBUFFERS = 13;
    SDL_GL_MULTISAMPLESAMPLES = 14;
    SDL_GL_ACCELERATED_VISUAL = 15;
    SDL_GL_RETAINED_BACKING = 16;
    SDL_GL_CONTEXT_MAJOR_VERSION = 17;
    SDL_GL_CONTEXT_MINOR_VERSION = 18;
    SDL_GL_CONTEXT_FLAGS = 19;
    SDL_GL_CONTEXT_PROFILE_MASK = 20;
    SDL_GL_SHARE_WITH_CURRENT_CONTEXT = 21;
    SDL_GL_FRAMEBUFFER_SRGB_CAPABLE = 22;
    SDL_GL_CONTEXT_RELEASE_BEHAVIOR = 23;
    SDL_GL_CONTEXT_RESET_NOTIFICATION = 24;
    SDL_GL_CONTEXT_NO_ERROR = 25;
    SDL_GL_FLOATBUFFERS = 26;
    SDL_GL_EGL_PLATFORM = 27;
};

pub const SDL_GLProfile := Uint32;
pub const SDL_GL_CONTEXT_PROFILE_CORE: c_int = 1;
pub const SDL_GL_CONTEXT_PROFILE_COMPATIBILITY: c_int = 2;
pub const SDL_GL_CONTEXT_PROFILE_ES: c_int = 4;
pub const SDL_GLContextFlag := Uint32;
pub const SDL_GL_CONTEXT_DEBUG_FLAG: c_int = 1;
pub const SDL_GL_CONTEXT_FORWARD_COMPATIBLE_FLAG: c_int = 2;
pub const SDL_GL_CONTEXT_ROBUST_ACCESS_FLAG: c_int = 4;
pub const SDL_GL_CONTEXT_RESET_ISOLATION_FLAG: c_int = 8;
pub const SDL_GLContextReleaseFlag := Uint32;
pub const SDL_GL_CONTEXT_RELEASE_BEHAVIOR_NONE: c_int = 0;
pub const SDL_GL_CONTEXT_RELEASE_BEHAVIOR_FLUSH: c_int = 1;
pub const SDL_GLContextResetNotification := Uint32;
pub const SDL_GL_CONTEXT_RESET_NO_NOTIFICATION: c_int = 0;
pub const SDL_GL_CONTEXT_RESET_LOSE_CONTEXT: c_int = 1;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumVideoDrivers: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetVideoDriver: fn(index: c_int) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentVideoDriver: fn() -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSystemTheme: fn() -> SDL_SystemTheme;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplays: fn(count: ?*mut c_int) -> ?*mut SDL_DisplayID;

@c_import(.{ library = "sdl" })
pub const SDL_GetPrimaryDisplay: fn() -> SDL_DisplayID;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayProperties: fn(displayID: SDL_DisplayID) -> SDL_PropertiesID;

pub const SDL_PROP_DISPLAY_HDR_ENABLED_BOOLEAN: *u8 = "SDL.display.HDR_enabled";
pub const SDL_PROP_DISPLAY_KMSDRM_PANEL_ORIENTATION_NUMBER: *u8 = "SDL.display.KMSDRM.panel_orientation";
pub const SDL_PROP_DISPLAY_WAYLAND_WL_OUTPUT_POINTER: *u8 = "SDL.display.wayland.wl_output";
pub const SDL_PROP_DISPLAY_WINDOWS_HMONITOR_POINTER: *u8 = "SDL.display.windows.hmonitor";

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayName: fn(displayID: SDL_DisplayID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayBounds: fn(displayID: SDL_DisplayID, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayUsableBounds: fn(displayID: SDL_DisplayID, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetNaturalDisplayOrientation: fn(displayID: SDL_DisplayID) -> SDL_DisplayOrientation;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentDisplayOrientation: fn(displayID: SDL_DisplayID) -> SDL_DisplayOrientation;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayContentScale: fn(displayID: SDL_DisplayID) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_GetFullscreenDisplayModes: fn(
    displayID: SDL_DisplayID,
    count: ?*mut c_int,
) -> ?*mut ?*mut SDL_DisplayMode;

@c_import(.{ library = "sdl" })
pub const SDL_GetClosestFullscreenDisplayMode: fn(
    displayID: SDL_DisplayID,
    w: c_int,
    h: c_int,
    refresh_rate: c_float,
    include_high_density_modes: b8,
    closest: ?*mut SDL_DisplayMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetDesktopDisplayMode: fn(displayID: SDL_DisplayID) -> ?*SDL_DisplayMode;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentDisplayMode: fn(displayID: SDL_DisplayID) -> ?*SDL_DisplayMode;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayForPoint: fn(point: ?*SDL_Point) -> SDL_DisplayID;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayForRect: fn(rect: ?*SDL_Rect) -> SDL_DisplayID;

@c_import(.{ library = "sdl" })
pub const SDL_GetDisplayForWindow: fn(window: ?*mut SDL_Window) -> SDL_DisplayID;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowPixelDensity: fn(window: ?*mut SDL_Window) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowDisplayScale: fn(window: ?*mut SDL_Window) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowFullscreenMode: fn(window: ?*mut SDL_Window, mode: ?*SDL_DisplayMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowFullscreenMode: fn(window: ?*mut SDL_Window) -> ?*SDL_DisplayMode;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowICCProfile: fn(window: ?*mut SDL_Window, size: ?*mut u64) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowPixelFormat: fn(window: ?*mut SDL_Window) -> SDL_PixelFormat;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindows: fn(count: ?*mut c_int) -> ?*mut ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_CreateWindow: fn(title: ?*u8, w: c_int, h: c_int, flags: SDL_WindowFlags) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_CreatePopupWindow: fn(
    parent: ?*mut SDL_Window,
    offset_x: c_int,
    offset_y: c_int,
    w: c_int,
    h: c_int,
    flags: SDL_WindowFlags,
) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_CreateWindowWithProperties: fn(props: SDL_PropertiesID) -> ?*mut SDL_Window;

pub const SDL_PROP_WINDOW_CREATE_ALWAYS_ON_TOP_BOOLEAN: *u8 = "SDL.window.create.always_on_top";
pub const SDL_PROP_WINDOW_CREATE_BORDERLESS_BOOLEAN: *u8 = "SDL.window.create.borderless";
pub const SDL_PROP_WINDOW_CREATE_CONSTRAIN_POPUP_BOOLEAN: *u8 = "SDL.window.create.constrain_popup";
pub const SDL_PROP_WINDOW_CREATE_FOCUSABLE_BOOLEAN: *u8 = "SDL.window.create.focusable";
pub const SDL_PROP_WINDOW_CREATE_EXTERNAL_GRAPHICS_CONTEXT_BOOLEAN: *u8 = "SDL.window.create.external_graphics_context";
pub const SDL_PROP_WINDOW_CREATE_FLAGS_NUMBER: *u8 = "SDL.window.create.flags";
pub const SDL_PROP_WINDOW_CREATE_FULLSCREEN_BOOLEAN: *u8 = "SDL.window.create.fullscreen";
pub const SDL_PROP_WINDOW_CREATE_HEIGHT_NUMBER: *u8 = "SDL.window.create.height";
pub const SDL_PROP_WINDOW_CREATE_HIDDEN_BOOLEAN: *u8 = "SDL.window.create.hidden";
pub const SDL_PROP_WINDOW_CREATE_HIGH_PIXEL_DENSITY_BOOLEAN: *u8 = "SDL.window.create.high_pixel_density";
pub const SDL_PROP_WINDOW_CREATE_MAXIMIZED_BOOLEAN: *u8 = "SDL.window.create.maximized";
pub const SDL_PROP_WINDOW_CREATE_MENU_BOOLEAN: *u8 = "SDL.window.create.menu";
pub const SDL_PROP_WINDOW_CREATE_METAL_BOOLEAN: *u8 = "SDL.window.create.metal";
pub const SDL_PROP_WINDOW_CREATE_MINIMIZED_BOOLEAN: *u8 = "SDL.window.create.minimized";
pub const SDL_PROP_WINDOW_CREATE_MODAL_BOOLEAN: *u8 = "SDL.window.create.modal";
pub const SDL_PROP_WINDOW_CREATE_MOUSE_GRABBED_BOOLEAN: *u8 = "SDL.window.create.mouse_grabbed";
pub const SDL_PROP_WINDOW_CREATE_OPENGL_BOOLEAN: *u8 = "SDL.window.create.opengl";
pub const SDL_PROP_WINDOW_CREATE_PARENT_POINTER: *u8 = "SDL.window.create.parent";
pub const SDL_PROP_WINDOW_CREATE_RESIZABLE_BOOLEAN: *u8 = "SDL.window.create.resizable";
pub const SDL_PROP_WINDOW_CREATE_TITLE_STRING: *u8 = "SDL.window.create.title";
pub const SDL_PROP_WINDOW_CREATE_TRANSPARENT_BOOLEAN: *u8 = "SDL.window.create.transparent";
pub const SDL_PROP_WINDOW_CREATE_TOOLTIP_BOOLEAN: *u8 = "SDL.window.create.tooltip";
pub const SDL_PROP_WINDOW_CREATE_UTILITY_BOOLEAN: *u8 = "SDL.window.create.utility";
pub const SDL_PROP_WINDOW_CREATE_VULKAN_BOOLEAN: *u8 = "SDL.window.create.vulkan";
pub const SDL_PROP_WINDOW_CREATE_WIDTH_NUMBER: *u8 = "SDL.window.create.width";
pub const SDL_PROP_WINDOW_CREATE_X_NUMBER: *u8 = "SDL.window.create.x";
pub const SDL_PROP_WINDOW_CREATE_Y_NUMBER: *u8 = "SDL.window.create.y";
pub const SDL_PROP_WINDOW_CREATE_COCOA_WINDOW_POINTER: *u8 = "SDL.window.create.cocoa.window";
pub const SDL_PROP_WINDOW_CREATE_COCOA_VIEW_POINTER: *u8 = "SDL.window.create.cocoa.view";
pub const SDL_PROP_WINDOW_CREATE_WINDOWSCENE_POINTER: *u8 = "SDL.window.create.uikit.windowscene";
pub const SDL_PROP_WINDOW_CREATE_WAYLAND_SURFACE_ROLE_CUSTOM_BOOLEAN: *u8 = "SDL.window.create.wayland.surface_role_custom";
pub const SDL_PROP_WINDOW_CREATE_WAYLAND_CREATE_EGL_WINDOW_BOOLEAN: *u8 = "SDL.window.create.wayland.create_egl_window";
pub const SDL_PROP_WINDOW_CREATE_WAYLAND_WINDOW_ID_STRING: *u8 = "SDL.window.create.wayland.window_id";
pub const SDL_PROP_WINDOW_CREATE_WAYLAND_WL_SURFACE_POINTER: *u8 = "SDL.window.create.wayland.wl_surface";
pub const SDL_PROP_WINDOW_CREATE_WAYLAND_ENABLE_INSETS_BOOLEAN: *u8 = "SDL.window.create.wayland.enable_insets";
pub const SDL_PROP_WINDOW_CREATE_WIN32_HWND_POINTER: *u8 = "SDL.window.create.win32.hwnd";
pub const SDL_PROP_WINDOW_CREATE_WIN32_PIXEL_FORMAT_HWND_POINTER: *u8 = "SDL.window.create.win32.pixel_format_hwnd";
pub const SDL_PROP_WINDOW_CREATE_WIN32_STYLE_EX_NUMBER: *u8 = "SDL.window.create.win32.style_ex";
pub const SDL_PROP_WINDOW_CREATE_X11_WINDOW_NUMBER: *u8 = "SDL.window.create.x11.window";
pub const SDL_PROP_WINDOW_CREATE_EMSCRIPTEN_CANVAS_ID_STRING: *u8 = "SDL.window.create.emscripten.canvas_id";
pub const SDL_PROP_WINDOW_CREATE_EMSCRIPTEN_KEYBOARD_ELEMENT_STRING: *u8 = "SDL.window.create.emscripten.keyboard_element";
pub const SDL_PROP_WINDOW_CREATE_VISIONOS_SETTINGS_STRING: *u8 = "SDL.window.create.visionos.settings";

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowID: fn(window: ?*mut SDL_Window) -> SDL_WindowID;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowFromID: fn(id: SDL_WindowID) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowParent: fn(window: ?*mut SDL_Window) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowProperties: fn(window: ?*mut SDL_Window) -> SDL_PropertiesID;

pub const SDL_PROP_WINDOW_SHAPE_POINTER: *u8 = "SDL.window.shape";
pub const SDL_PROP_WINDOW_HDR_ENABLED_BOOLEAN: *u8 = "SDL.window.HDR_enabled";
pub const SDL_PROP_WINDOW_SDR_WHITE_LEVEL_FLOAT: *u8 = "SDL.window.SDR_white_level";
pub const SDL_PROP_WINDOW_HDR_HEADROOM_FLOAT: *u8 = "SDL.window.HDR_headroom";
pub const SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER: *u8 = "SDL.window.android.window";
pub const SDL_PROP_WINDOW_ANDROID_SURFACE_POINTER: *u8 = "SDL.window.android.surface";
pub const SDL_PROP_WINDOW_OPENHARMONY_XCOMPONENT_POINTER: *u8 = "SDL.window.openharmony.xcomponent";
pub const SDL_PROP_WINDOW_OPENHARMONY_WINDOW_POINTER: *u8 = "SDL.window.openharmony.window";
pub const SDL_PROP_WINDOW_OPENHARMONY_SURFACE_POINTER: *u8 = "SDL.window.openharmony.surface";
pub const SDL_PROP_WINDOW_UIKIT_WINDOW_POINTER: *u8 = "SDL.window.uikit.window";
pub const SDL_PROP_WINDOW_UIKIT_METAL_VIEW_TAG_NUMBER: *u8 = "SDL.window.uikit.metal_view_tag";
pub const SDL_PROP_WINDOW_UIKIT_OPENGL_FRAMEBUFFER_NUMBER: *u8 = "SDL.window.uikit.opengl.framebuffer";
pub const SDL_PROP_WINDOW_UIKIT_OPENGL_RENDERBUFFER_NUMBER: *u8 = "SDL.window.uikit.opengl.renderbuffer";
pub const SDL_PROP_WINDOW_UIKIT_OPENGL_RESOLVE_FRAMEBUFFER_NUMBER: *u8 = "SDL.window.uikit.opengl.resolve_framebuffer";
pub const SDL_PROP_WINDOW_KMSDRM_DEVICE_INDEX_NUMBER: *u8 = "SDL.window.kmsdrm.dev_index";
pub const SDL_PROP_WINDOW_KMSDRM_DRM_FD_NUMBER: *u8 = "SDL.window.kmsdrm.drm_fd";
pub const SDL_PROP_WINDOW_KMSDRM_GBM_DEVICE_POINTER: *u8 = "SDL.window.kmsdrm.gbm_dev";
pub const SDL_PROP_WINDOW_COCOA_WINDOW_POINTER: *u8 = "SDL.window.cocoa.window";
pub const SDL_PROP_WINDOW_COCOA_METAL_VIEW_TAG_NUMBER: *u8 = "SDL.window.cocoa.metal_view_tag";
pub const SDL_PROP_WINDOW_OPENVR_OVERLAY_ID_NUMBER: *u8 = "SDL.window.openvr.overlay_id";
pub const SDL_PROP_WINDOW_QNX_WINDOW_POINTER: *u8 = "SDL.window.qnx.window";
pub const SDL_PROP_WINDOW_QNX_SURFACE_POINTER: *u8 = "SDL.window.qnx.surface";
pub const SDL_PROP_WINDOW_VIVANTE_DISPLAY_POINTER: *u8 = "SDL.window.vivante.display";
pub const SDL_PROP_WINDOW_VIVANTE_WINDOW_POINTER: *u8 = "SDL.window.vivante.window";
pub const SDL_PROP_WINDOW_VIVANTE_SURFACE_POINTER: *u8 = "SDL.window.vivante.surface";
pub const SDL_PROP_WINDOW_WIN32_HWND_POINTER: *u8 = "SDL.window.win32.hwnd";
pub const SDL_PROP_WINDOW_WIN32_HDC_POINTER: *u8 = "SDL.window.win32.hdc";
pub const SDL_PROP_WINDOW_WIN32_INSTANCE_POINTER: *u8 = "SDL.window.win32.instance";
pub const SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER: *u8 = "SDL.window.wayland.display";
pub const SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER: *u8 = "SDL.window.wayland.surface";
pub const SDL_PROP_WINDOW_WAYLAND_VIEWPORT_POINTER: *u8 = "SDL.window.wayland.viewport";
pub const SDL_PROP_WINDOW_WAYLAND_EGL_WINDOW_POINTER: *u8 = "SDL.window.wayland.egl_window";
pub const SDL_PROP_WINDOW_WAYLAND_WINDOW_ID_STRING: *u8 = "SDL.window.wayland.window_id";
pub const SDL_PROP_WINDOW_WAYLAND_XDG_SURFACE_POINTER: *u8 = "SDL.window.wayland.xdg_surface";
pub const SDL_PROP_WINDOW_WAYLAND_XDG_TOPLEVEL_POINTER: *u8 = "SDL.window.wayland.xdg_toplevel";
pub const SDL_PROP_WINDOW_WAYLAND_XDG_TOPLEVEL_EXPORT_HANDLE_STRING: *u8 = "SDL.window.wayland.xdg_toplevel_export_handle";
pub const SDL_PROP_WINDOW_WAYLAND_XDG_POPUP_POINTER: *u8 = "SDL.window.wayland.xdg_popup";
pub const SDL_PROP_WINDOW_WAYLAND_XDG_POSITIONER_POINTER: *u8 = "SDL.window.wayland.xdg_positioner";
pub const SDL_PROP_WINDOW_WAYLAND_BORDER_INSET_LEFT_NUMBER: *u8 = "SDL.window.wayland.border_inset_left";
pub const SDL_PROP_WINDOW_WAYLAND_BORDER_INSET_TOP_NUMBER: *u8 = "SDL.window.wayland.border_inset_top";
pub const SDL_PROP_WINDOW_WAYLAND_BORDER_INSET_RIGHT_NUMBER: *u8 = "SDL.window.wayland.border_inset_right";
pub const SDL_PROP_WINDOW_WAYLAND_BORDER_INSET_BOTTOM_NUMBER: *u8 = "SDL.window.wayland.border_inset_bottom";
pub const SDL_PROP_WINDOW_X11_DISPLAY_POINTER: *u8 = "SDL.window.x11.display";
pub const SDL_PROP_WINDOW_X11_SCREEN_NUMBER: *u8 = "SDL.window.x11.screen";
pub const SDL_PROP_WINDOW_X11_WINDOW_NUMBER: *u8 = "SDL.window.x11.window";
pub const SDL_PROP_WINDOW_EMSCRIPTEN_CANVAS_ID_STRING: *u8 = "SDL.window.emscripten.canvas_id";
pub const SDL_PROP_WINDOW_EMSCRIPTEN_KEYBOARD_ELEMENT_STRING: *u8 = "SDL.window.emscripten.keyboard_element";
pub const SDL_PROP_WINDOW_VISIONOS_SETTINGS_STRING: *u8 = "SDL.window.visionos.settings";

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowFlags: fn(window: ?*mut SDL_Window) -> SDL_WindowFlags;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowTitle: fn(window: ?*mut SDL_Window, title: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowTitle: fn(window: ?*mut SDL_Window) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowIcon: fn(window: ?*mut SDL_Window, icon: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowPosition: fn(window: ?*mut SDL_Window, x: c_int, y: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowPosition: fn(window: ?*mut SDL_Window, x: ?*mut c_int, y: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowSize: fn(window: ?*mut SDL_Window, w: c_int, h: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowSize: fn(window: ?*mut SDL_Window, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowSafeArea: fn(window: ?*mut SDL_Window, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowAspectRatio: fn(window: ?*mut SDL_Window, min_aspect: c_float, max_aspect: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowAspectRatio: fn(
    window: ?*mut SDL_Window,
    min_aspect: ?*mut c_float,
    max_aspect: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowBordersSize: fn(
    window: ?*mut SDL_Window,
    top: ?*mut c_int,
    left: ?*mut c_int,
    bottom: ?*mut c_int,
    right: ?*mut c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowSizeInPixels: fn(window: ?*mut SDL_Window, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowMinimumSize: fn(window: ?*mut SDL_Window, min_w: c_int, min_h: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowMinimumSize: fn(window: ?*mut SDL_Window, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowMaximumSize: fn(window: ?*mut SDL_Window, max_w: c_int, max_h: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowMaximumSize: fn(window: ?*mut SDL_Window, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowBordered: fn(window: ?*mut SDL_Window, bordered: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowResizable: fn(window: ?*mut SDL_Window, resizable: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowAlwaysOnTop: fn(window: ?*mut SDL_Window, on_top: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowFillDocument: fn(window: ?*mut SDL_Window, fill: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ShowWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HideWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RaiseWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_MaximizeWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_MinimizeWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RestoreWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowFullscreen: fn(window: ?*mut SDL_Window, fullscreen: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SyncWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WindowHasSurface: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowSurface: fn(window: ?*mut SDL_Window) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowSurfaceVSync: fn(window: ?*mut SDL_Window, vsync: c_int) -> b8;

pub const SDL_WINDOW_SURFACE_VSYNC_DISABLED: c_int = 0;
pub const SDL_WINDOW_SURFACE_VSYNC_ADAPTIVE: c_int = -1;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowSurfaceVSync: fn(window: ?*mut SDL_Window, vsync: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateWindowSurface: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateWindowSurfaceRects: fn(window: ?*mut SDL_Window, rects: ?*SDL_Rect, numrects: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyWindowSurface: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowKeyboardGrab: fn(window: ?*mut SDL_Window, grabbed: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowMouseGrab: fn(window: ?*mut SDL_Window, grabbed: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowKeyboardGrab: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowMouseGrab: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGrabbedWindow: fn() -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowMouseRect: fn(window: ?*mut SDL_Window, rect: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowMouseRect: fn(window: ?*mut SDL_Window) -> ?*SDL_Rect;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowOpacity: fn(window: ?*mut SDL_Window, opacity: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowOpacity: fn(window: ?*mut SDL_Window) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowParent: fn(window: ?*mut SDL_Window, parent: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowModal: fn(window: ?*mut SDL_Window, modal: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowFocusable: fn(window: ?*mut SDL_Window, focusable: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ShowWindowSystemMenu: fn(window: ?*mut SDL_Window, x: c_int, y: c_int) -> b8;

pub const SDL_HitTestResult := enum open u32 {
    SDL_HITTEST_NORMAL = 0;
    SDL_HITTEST_DRAGGABLE = 1;
    SDL_HITTEST_RESIZE_TOPLEFT = 2;
    SDL_HITTEST_RESIZE_TOP = 3;
    SDL_HITTEST_RESIZE_TOPRIGHT = 4;
    SDL_HITTEST_RESIZE_RIGHT = 5;
    SDL_HITTEST_RESIZE_BOTTOMRIGHT = 6;
    SDL_HITTEST_RESIZE_BOTTOM = 7;
    SDL_HITTEST_RESIZE_BOTTOMLEFT = 8;
    SDL_HITTEST_RESIZE_LEFT = 9;
};

pub const SDL_HitTest := ?c_fn(
    fn(argument_0: ?*mut SDL_Window, argument_1: ?*SDL_Point, argument_2: ?*mut u8) -> SDL_HitTestResult,
);

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowHitTest: fn(window: ?*mut SDL_Window, callback: SDL_HitTest, callback_data: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowShape: fn(window: ?*mut SDL_Window, shape: ?*mut SDL_Surface) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_FlashWindow: fn(window: ?*mut SDL_Window, operation: SDL_FlashOperation) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowProgressState: fn(window: ?*mut SDL_Window, state: SDL_ProgressState) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowProgressState: fn(window: ?*mut SDL_Window) -> SDL_ProgressState;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowProgressValue: fn(window: ?*mut SDL_Window, value: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowProgressValue: fn(window: ?*mut SDL_Window) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyWindow: fn(window: ?*mut SDL_Window);

@c_import(.{ library = "sdl" })
pub const SDL_ScreenSaverEnabled: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_EnableScreenSaver: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DisableScreenSaver: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_LoadLibrary: fn(path: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_GetProcAddress: fn(proc: ?*u8) -> SDL_FunctionPointer;

@c_import(.{ library = "sdl" })
pub const SDL_EGL_GetProcAddress: fn(proc: ?*u8) -> SDL_FunctionPointer;

@c_import(.{ library = "sdl" })
pub const SDL_GL_UnloadLibrary: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GL_ExtensionSupported: fn(extension: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_ResetAttributes: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GL_SetAttribute: fn(attr: SDL_GLAttr, value: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_GetAttribute: fn(attr: SDL_GLAttr, value: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_CreateContext: fn(window: ?*mut SDL_Window) -> SDL_GLContext;

@c_import(.{ library = "sdl" })
pub const SDL_GL_MakeCurrent: fn(window: ?*mut SDL_Window, context: SDL_GLContext) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_GetCurrentWindow: fn() -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GL_GetCurrentContext: fn() -> SDL_GLContext;

@c_import(.{ library = "sdl" })
pub const SDL_EGL_GetCurrentDisplay: fn() -> SDL_EGLDisplay;

@c_import(.{ library = "sdl" })
pub const SDL_EGL_GetCurrentConfig: fn() -> SDL_EGLConfig;

@c_import(.{ library = "sdl" })
pub const SDL_EGL_GetWindowSurface: fn(window: ?*mut SDL_Window) -> SDL_EGLSurface;

@c_import(.{ library = "sdl" })
pub const SDL_EGL_SetAttributeCallbacks: fn(
    platformAttribCallback: SDL_EGLAttribArrayCallback,
    surfaceAttribCallback: SDL_EGLIntArrayCallback,
    contextAttribCallback: SDL_EGLIntArrayCallback,
    userdata: ?*mut u8,
);

@c_import(.{ library = "sdl" })
pub const SDL_GL_SetSwapInterval: fn(interval: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_GetSwapInterval: fn(interval: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_SwapWindow: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GL_DestroyContext: fn(context: SDL_GLContext) -> b8;

pub const SDL_ELF_NOTE_DLOPEN_PRIORITY_SUGGESTED: *u8 = "suggested";
pub const SDL_ELF_NOTE_DLOPEN_PRIORITY_RECOMMENDED: *u8 = "recommended";
pub const SDL_ELF_NOTE_DLOPEN_PRIORITY_REQUIRED: *u8 = "required";
pub const SDL_ELF_NOTE_DLOPEN_VENDOR: *u8 = "FDO";
pub const SDL_ELF_NOTE_DLOPEN_TYPE: c_uint = 1081871370;

pub const SDL_EventType := enum open u32 {
    SDL_EVENT_FIRST = 0;
    SDL_EVENT_QUIT = 256;
    SDL_EVENT_TERMINATING = 257;
    SDL_EVENT_LOW_MEMORY = 258;
    SDL_EVENT_WILL_ENTER_BACKGROUND = 259;
    SDL_EVENT_DID_ENTER_BACKGROUND = 260;
    SDL_EVENT_WILL_ENTER_FOREGROUND = 261;
    SDL_EVENT_DID_ENTER_FOREGROUND = 262;
    SDL_EVENT_LOCALE_CHANGED = 263;
    SDL_EVENT_SYSTEM_THEME_CHANGED = 264;
    SDL_EVENT_DISPLAY_ORIENTATION = 337;
    SDL_EVENT_DISPLAY_ADDED = 338;
    SDL_EVENT_DISPLAY_REMOVED = 339;
    SDL_EVENT_DISPLAY_MOVED = 340;
    SDL_EVENT_DISPLAY_DESKTOP_MODE_CHANGED = 341;
    SDL_EVENT_DISPLAY_CURRENT_MODE_CHANGED = 342;
    SDL_EVENT_DISPLAY_CONTENT_SCALE_CHANGED = 343;
    SDL_EVENT_DISPLAY_USABLE_BOUNDS_CHANGED = 344;
    SDL_EVENT_WINDOW_SHOWN = 514;
    SDL_EVENT_WINDOW_HIDDEN = 515;
    SDL_EVENT_WINDOW_EXPOSED = 516;
    SDL_EVENT_WINDOW_MOVED = 517;
    SDL_EVENT_WINDOW_RESIZED = 518;
    SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED = 519;
    SDL_EVENT_WINDOW_METAL_VIEW_RESIZED = 520;
    SDL_EVENT_WINDOW_MINIMIZED = 521;
    SDL_EVENT_WINDOW_MAXIMIZED = 522;
    SDL_EVENT_WINDOW_RESTORED = 523;
    SDL_EVENT_WINDOW_MOUSE_ENTER = 524;
    SDL_EVENT_WINDOW_MOUSE_LEAVE = 525;
    SDL_EVENT_WINDOW_FOCUS_GAINED = 526;
    SDL_EVENT_WINDOW_FOCUS_LOST = 527;
    SDL_EVENT_WINDOW_CLOSE_REQUESTED = 528;
    SDL_EVENT_WINDOW_HIT_TEST = 529;
    SDL_EVENT_WINDOW_ICCPROF_CHANGED = 530;
    SDL_EVENT_WINDOW_DISPLAY_CHANGED = 531;
    SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED = 532;
    SDL_EVENT_WINDOW_SAFE_AREA_CHANGED = 533;
    SDL_EVENT_WINDOW_OCCLUDED = 534;
    SDL_EVENT_WINDOW_ENTER_FULLSCREEN = 535;
    SDL_EVENT_WINDOW_LEAVE_FULLSCREEN = 536;
    SDL_EVENT_WINDOW_DESTROYED = 537;
    SDL_EVENT_WINDOW_HDR_STATE_CHANGED = 538;
    SDL_EVENT_WINDOW_SETTINGS_CHANGED = 539;
    SDL_EVENT_KEY_DOWN = 768;
    SDL_EVENT_KEY_UP = 769;
    SDL_EVENT_TEXT_EDITING = 770;
    SDL_EVENT_TEXT_INPUT = 771;
    SDL_EVENT_KEYMAP_CHANGED = 772;
    SDL_EVENT_KEYBOARD_ADDED = 773;
    SDL_EVENT_KEYBOARD_REMOVED = 774;
    SDL_EVENT_TEXT_EDITING_CANDIDATES = 775;
    SDL_EVENT_SCREEN_KEYBOARD_SHOWN = 776;
    SDL_EVENT_SCREEN_KEYBOARD_HIDDEN = 777;
    SDL_EVENT_MOUSE_MOTION = 1024;
    SDL_EVENT_MOUSE_BUTTON_DOWN = 1025;
    SDL_EVENT_MOUSE_BUTTON_UP = 1026;
    SDL_EVENT_MOUSE_WHEEL = 1027;
    SDL_EVENT_MOUSE_ADDED = 1028;
    SDL_EVENT_MOUSE_REMOVED = 1029;
    SDL_EVENT_JOYSTICK_AXIS_MOTION = 1536;
    SDL_EVENT_JOYSTICK_BALL_MOTION = 1537;
    SDL_EVENT_JOYSTICK_HAT_MOTION = 1538;
    SDL_EVENT_JOYSTICK_BUTTON_DOWN = 1539;
    SDL_EVENT_JOYSTICK_BUTTON_UP = 1540;
    SDL_EVENT_JOYSTICK_ADDED = 1541;
    SDL_EVENT_JOYSTICK_REMOVED = 1542;
    SDL_EVENT_JOYSTICK_BATTERY_UPDATED = 1543;
    SDL_EVENT_JOYSTICK_UPDATE_COMPLETE = 1544;
    SDL_EVENT_GAMEPAD_AXIS_MOTION = 1616;
    SDL_EVENT_GAMEPAD_BUTTON_DOWN = 1617;
    SDL_EVENT_GAMEPAD_BUTTON_UP = 1618;
    SDL_EVENT_GAMEPAD_ADDED = 1619;
    SDL_EVENT_GAMEPAD_REMOVED = 1620;
    SDL_EVENT_GAMEPAD_REMAPPED = 1621;
    SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN = 1622;
    SDL_EVENT_GAMEPAD_TOUCHPAD_MOTION = 1623;
    SDL_EVENT_GAMEPAD_TOUCHPAD_UP = 1624;
    SDL_EVENT_GAMEPAD_SENSOR_UPDATE = 1625;
    SDL_EVENT_GAMEPAD_UPDATE_COMPLETE = 1626;
    SDL_EVENT_GAMEPAD_STEAM_HANDLE_UPDATED = 1627;
    SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH = 1628;
    SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE = 1629;
    SDL_EVENT_FINGER_DOWN = 1792;
    SDL_EVENT_FINGER_UP = 1793;
    SDL_EVENT_FINGER_MOTION = 1794;
    SDL_EVENT_FINGER_CANCELED = 1795;
    SDL_EVENT_PINCH_BEGIN = 1808;
    SDL_EVENT_PINCH_UPDATE = 1809;
    SDL_EVENT_PINCH_END = 1810;
    SDL_EVENT_CLIPBOARD_UPDATE = 2304;
    SDL_EVENT_DROP_FILE = 4096;
    SDL_EVENT_DROP_TEXT = 4097;
    SDL_EVENT_DROP_BEGIN = 4098;
    SDL_EVENT_DROP_COMPLETE = 4099;
    SDL_EVENT_DROP_POSITION = 4100;
    SDL_EVENT_AUDIO_DEVICE_ADDED = 4352;
    SDL_EVENT_AUDIO_DEVICE_REMOVED = 4353;
    SDL_EVENT_AUDIO_DEVICE_FORMAT_CHANGED = 4354;
    SDL_EVENT_SENSOR_UPDATE = 4608;
    SDL_EVENT_PEN_PROXIMITY_IN = 4864;
    SDL_EVENT_PEN_PROXIMITY_OUT = 4865;
    SDL_EVENT_PEN_DOWN = 4866;
    SDL_EVENT_PEN_UP = 4867;
    SDL_EVENT_PEN_BUTTON_DOWN = 4868;
    SDL_EVENT_PEN_BUTTON_UP = 4869;
    SDL_EVENT_PEN_MOTION = 4870;
    SDL_EVENT_PEN_AXIS = 4871;
    SDL_EVENT_CAMERA_DEVICE_ADDED = 5120;
    SDL_EVENT_CAMERA_DEVICE_REMOVED = 5121;
    SDL_EVENT_CAMERA_DEVICE_APPROVED = 5122;
    SDL_EVENT_CAMERA_DEVICE_DENIED = 5123;
    SDL_EVENT_NOTIFICATION_ACTION_INVOKED = 5376;
    SDL_EVENT_RENDER_TARGETS_RESET = 8192;
    SDL_EVENT_RENDER_DEVICE_RESET = 8193;
    SDL_EVENT_RENDER_DEVICE_LOST = 8194;
    SDL_EVENT_PRIVATE0 = 16384;
    SDL_EVENT_PRIVATE1 = 16385;
    SDL_EVENT_PRIVATE2 = 16386;
    SDL_EVENT_PRIVATE3 = 16387;
    SDL_EVENT_POLL_SENTINEL = 32512;
    SDL_EVENT_USER = 32768;
    SDL_EVENT_LAST = 65535;
    SDL_EVENT_ENUM_PADDING = 2147483647;
};
pub const SDL_EventType.SDL_EVENT_DISPLAY_FIRST: SDL_EventType = .SDL_EVENT_DISPLAY_ORIENTATION;
pub const SDL_EventType.SDL_EVENT_DISPLAY_LAST: SDL_EventType = .SDL_EVENT_DISPLAY_USABLE_BOUNDS_CHANGED;
pub const SDL_EventType.SDL_EVENT_WINDOW_FIRST: SDL_EventType = .SDL_EVENT_WINDOW_SHOWN;
pub const SDL_EventType.SDL_EVENT_WINDOW_LAST: SDL_EventType = .SDL_EVENT_WINDOW_SETTINGS_CHANGED;
pub const SDL_EventType.SDL_EVENT_KEYBOARD_FIRST: SDL_EventType = .SDL_EVENT_KEY_DOWN;
pub const SDL_EventType.SDL_EVENT_KEYBOARD_LAST: SDL_EventType = .SDL_EVENT_SCREEN_KEYBOARD_HIDDEN;
pub const SDL_EventType.SDL_EVENT_MOUSE_FIRST: SDL_EventType = .SDL_EVENT_MOUSE_MOTION;
pub const SDL_EventType.SDL_EVENT_MOUSE_LAST: SDL_EventType = .SDL_EVENT_MOUSE_REMOVED;
pub const SDL_EventType.SDL_EVENT_JOYSTICK_FIRST: SDL_EventType = .SDL_EVENT_JOYSTICK_AXIS_MOTION;
pub const SDL_EventType.SDL_EVENT_JOYSTICK_LAST: SDL_EventType = .SDL_EVENT_JOYSTICK_UPDATE_COMPLETE;
pub const SDL_EventType.SDL_EVENT_GAMEPAD_FIRST: SDL_EventType = .SDL_EVENT_GAMEPAD_AXIS_MOTION;
pub const SDL_EventType.SDL_EVENT_GAMEPAD_LAST: SDL_EventType = .SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE;
pub const SDL_EventType.SDL_EVENT_FINGER_FIRST: SDL_EventType = .SDL_EVENT_FINGER_DOWN;
pub const SDL_EventType.SDL_EVENT_FINGER_LAST: SDL_EventType = .SDL_EVENT_FINGER_CANCELED;
pub const SDL_EventType.SDL_EVENT_PINCH_FIRST: SDL_EventType = .SDL_EVENT_PINCH_BEGIN;
pub const SDL_EventType.SDL_EVENT_PINCH_LAST: SDL_EventType = .SDL_EVENT_PINCH_END;
pub const SDL_EventType.SDL_EVENT_CLIPBOARD_FIRST: SDL_EventType = .SDL_EVENT_CLIPBOARD_UPDATE;
pub const SDL_EventType.SDL_EVENT_CLIPBOARD_LAST: SDL_EventType = .SDL_EVENT_CLIPBOARD_UPDATE;
pub const SDL_EventType.SDL_EVENT_DROP_FIRST: SDL_EventType = .SDL_EVENT_DROP_FILE;
pub const SDL_EventType.SDL_EVENT_DROP_LAST: SDL_EventType = .SDL_EVENT_DROP_POSITION;
pub const SDL_EventType.SDL_EVENT_AUDIO_DEVICE_FIRST: SDL_EventType = .SDL_EVENT_AUDIO_DEVICE_ADDED;
pub const SDL_EventType.SDL_EVENT_AUDIO_DEVICE_LAST: SDL_EventType = .SDL_EVENT_AUDIO_DEVICE_FORMAT_CHANGED;
pub const SDL_EventType.SDL_EVENT_SENSOR_FIRST: SDL_EventType = .SDL_EVENT_SENSOR_UPDATE;
pub const SDL_EventType.SDL_EVENT_SENSOR_LAST: SDL_EventType = .SDL_EVENT_SENSOR_UPDATE;
pub const SDL_EventType.SDL_EVENT_PEN_FIRST: SDL_EventType = .SDL_EVENT_PEN_PROXIMITY_IN;
pub const SDL_EventType.SDL_EVENT_PEN_LAST: SDL_EventType = .SDL_EVENT_PEN_AXIS;
pub const SDL_EventType.SDL_EVENT_CAMERA_DEVICE_FIRST: SDL_EventType = .SDL_EVENT_CAMERA_DEVICE_ADDED;
pub const SDL_EventType.SDL_EVENT_CAMERA_DEVICE_LAST: SDL_EventType = .SDL_EVENT_CAMERA_DEVICE_DENIED;
pub const SDL_EventType.SDL_EVENT_NOTIFICATION_FIRST: SDL_EventType = .SDL_EVENT_NOTIFICATION_ACTION_INVOKED;
pub const SDL_EventType.SDL_EVENT_NOTIFICATION_LAST: SDL_EventType = .SDL_EVENT_NOTIFICATION_ACTION_INVOKED;
pub const SDL_EventType.SDL_EVENT_RENDER_FIRST: SDL_EventType = .SDL_EVENT_RENDER_TARGETS_RESET;
pub const SDL_EventType.SDL_EVENT_RENDER_LAST: SDL_EventType = .SDL_EVENT_RENDER_DEVICE_LOST;

@c_layout
pub const SDL_CommonEvent := struct {
    type: Uint32 = 0;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
};

@c_layout
pub const SDL_DisplayEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    displayID: SDL_DisplayID = 0;
    data1: Sint32 = 0;
    data2: Sint32 = 0;
};

@c_layout
pub const SDL_WindowEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    data1: Sint32 = 0;
    data2: Sint32 = 0;
};

@c_layout
pub const SDL_KeyboardDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_KeyboardID = 0;
};

@c_layout
pub const SDL_KeyboardEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_KeyboardID = 0;
    scancode: SDL_Scancode = .SDL_SCANCODE_UNKNOWN;
    key: SDL_Keycode = 0;
    mod: SDL_Keymod = 0;
    raw: Uint16 = 0;
    down: b8 = false;
    repeat: b8 = false;
};

@c_layout
pub const SDL_TextEditingEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    text: ?*u8 = .none;
    start: Sint32 = 0;
    length: Sint32 = 0;
};

@c_layout
pub const SDL_TextEditingCandidatesEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    candidates: ?*?*u8 = .none;
    num_candidates: Sint32 = 0;
    selected_candidate: Sint32 = 0;
    horizontal: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_TextInputEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    text: ?*u8 = .none;
};

@c_layout
pub const SDL_MouseDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_MouseID = 0;
};

@c_layout
pub const SDL_MouseMotionEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_MouseID = 0;
    state: SDL_MouseButtonFlags = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    xrel: c_float = 0.0;
    yrel: c_float = 0.0;
};

@c_layout
pub const SDL_MouseButtonEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_MouseID = 0;
    button: Uint8 = 0;
    down: b8 = false;
    clicks: Uint8 = 0;
    padding: Uint8 = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
};

@c_layout
pub const SDL_MouseWheelEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_MouseID = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    direction: SDL_MouseWheelDirection = .SDL_MOUSEWHEEL_NORMAL;
    mouse_x: c_float = 0.0;
    mouse_y: c_float = 0.0;
    integer_x: Sint32 = 0;
    integer_y: Sint32 = 0;
};

@c_layout
pub const SDL_JoyAxisEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    axis: Uint8 = 0;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
    value: Sint16 = 0;
    padding4: Uint16 = 0;
};

@c_layout
pub const SDL_JoyBallEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    ball: Uint8 = 0;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
    xrel: Sint16 = 0;
    yrel: Sint16 = 0;
};

@c_layout
pub const SDL_JoyHatEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    hat: Uint8 = 0;
    value: Uint8 = 0;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_JoyButtonEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    button: Uint8 = 0;
    down: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_JoyDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
};

@c_layout
pub const SDL_JoyBatteryEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    state: SDL_PowerState = .SDL_POWERSTATE_UNKNOWN;
    percent: c_int = 0;
};

@c_layout
pub const SDL_GamepadAxisEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    axis: Uint8 = 0;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
    value: Sint16 = 0;
    padding4: Uint16 = 0;
};

@c_layout
pub const SDL_GamepadButtonEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    button: Uint8 = 0;
    down: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_GamepadDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
};

@c_layout
pub const SDL_GamepadTouchpadEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    touchpad: Sint32 = 0;
    finger: Sint32 = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    pressure: c_float = 0.0;
};

@c_layout
pub const SDL_GamepadSensorEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    sensor: Sint32 = 0;
    data: c_float[3] = .{};
    sensor_timestamp: Uint64 = 0;
};

@c_layout
pub const SDL_GamepadCapSenseEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_JoystickID = 0;
    capsense: Uint8 = 0;
    down: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_AudioDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_AudioDeviceID = 0;
    recording: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_CameraDeviceEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_CameraID = 0;
};

@c_layout
pub const SDL_NotificationEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_NotificationID = 0;
    action_id: ?*u8 = .none;
};

@c_layout
pub const SDL_RenderEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
};

@c_layout
pub const SDL_TouchFingerEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    touchID: SDL_TouchID = 0;
    fingerID: SDL_FingerID = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    dx: c_float = 0.0;
    dy: c_float = 0.0;
    pressure: c_float = 0.0;
    windowID: SDL_WindowID = 0;
};

@c_layout
pub const SDL_PinchFingerEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    scale: c_float = 0.0;
    windowID: SDL_WindowID = 0;
    span_x: c_float = 0.0;
    span_y: c_float = 0.0;
    focus_x: c_float = 0.0;
    focus_y: c_float = 0.0;
};

@c_layout
pub const SDL_PenProximityEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_PenID = 0;
    pen_state: SDL_PenInputFlags = 0;
};

@c_layout
pub const SDL_PenMotionEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_PenID = 0;
    pen_state: SDL_PenInputFlags = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
};

@c_layout
pub const SDL_PenTouchEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_PenID = 0;
    pen_state: SDL_PenInputFlags = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    eraser: b8 = false;
    down: b8 = false;
};

@c_layout
pub const SDL_PenButtonEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_PenID = 0;
    pen_state: SDL_PenInputFlags = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    button: Uint8 = 0;
    down: b8 = false;
};

@c_layout
pub const SDL_PenAxisEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    which: SDL_PenID = 0;
    pen_state: SDL_PenInputFlags = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    axis: SDL_PenAxis = .SDL_PEN_AXIS_PRESSURE;
    value: c_float = 0.0;
};

@c_layout
pub const SDL_DropEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    source: ?*u8 = .none;
    data: ?*u8 = .none;
};

@c_layout
pub const SDL_ClipboardEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    owner: b8 = false;
    num_mime_types: Sint32 = 0;
    mime_types: ?*mut ?*u8 = .none;
};

@c_layout
pub const SDL_SensorEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    which: SDL_SensorID = 0;
    data: c_float[6] = .{};
    sensor_timestamp: Uint64 = 0;
};

@c_layout
pub const SDL_QuitEvent := struct {
    type: SDL_EventType = .SDL_EVENT_FIRST;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
};

@c_layout
pub const SDL_UserEvent := struct {
    type: Uint32 = 0;
    reserved: Uint32 = 0;
    timestamp: Uint64 = 0;
    windowID: SDL_WindowID = 0;
    code: Sint32 = 0;
    data1: ?*mut u8 = .none;
    data2: ?*mut u8 = .none;
};

@c_union
pub const SDL_Event := union {
    type: Uint32;
    common: SDL_CommonEvent;
    display: SDL_DisplayEvent;
    window: SDL_WindowEvent;
    kdevice: SDL_KeyboardDeviceEvent;
    key: SDL_KeyboardEvent;
    edit: SDL_TextEditingEvent;
    edit_candidates: SDL_TextEditingCandidatesEvent;
    text: SDL_TextInputEvent;
    mdevice: SDL_MouseDeviceEvent;
    motion: SDL_MouseMotionEvent;
    button: SDL_MouseButtonEvent;
    wheel: SDL_MouseWheelEvent;
    jdevice: SDL_JoyDeviceEvent;
    jaxis: SDL_JoyAxisEvent;
    jball: SDL_JoyBallEvent;
    jhat: SDL_JoyHatEvent;
    jbutton: SDL_JoyButtonEvent;
    jbattery: SDL_JoyBatteryEvent;
    gdevice: SDL_GamepadDeviceEvent;
    gaxis: SDL_GamepadAxisEvent;
    gbutton: SDL_GamepadButtonEvent;
    gtouchpad: SDL_GamepadTouchpadEvent;
    gsensor: SDL_GamepadSensorEvent;
    gcapsense: SDL_GamepadCapSenseEvent;
    adevice: SDL_AudioDeviceEvent;
    cdevice: SDL_CameraDeviceEvent;
    sensor: SDL_SensorEvent;
    quit: SDL_QuitEvent;
    user: SDL_UserEvent;
    tfinger: SDL_TouchFingerEvent;
    pinch: SDL_PinchFingerEvent;
    pproximity: SDL_PenProximityEvent;
    ptouch: SDL_PenTouchEvent;
    pmotion: SDL_PenMotionEvent;
    pbutton: SDL_PenButtonEvent;
    paxis: SDL_PenAxisEvent;
    render: SDL_RenderEvent;
    drop: SDL_DropEvent;
    clipboard: SDL_ClipboardEvent;
    notification: SDL_NotificationEvent;
    padding: u8[128];
};

@c_import(.{ library = "sdl" })
pub const SDL_PumpEvents: fn();

pub const SDL_EventAction := enum open u32 {
    SDL_ADDEVENT = 0;
    SDL_PEEKEVENT = 1;
    SDL_GETEVENT = 2;
};

@c_import(.{ library = "sdl" })
pub const SDL_PeepEvents: fn(
    events: ?*mut SDL_Event,
    numevents: c_int,
    action: SDL_EventAction,
    minType: Uint32,
    maxType: Uint32,
) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_HasEvent: fn(type: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasEvents: fn(minType: Uint32, maxType: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_FlushEvent: fn(type: Uint32);

@c_import(.{ library = "sdl" })
pub const SDL_FlushEvents: fn(minType: Uint32, maxType: Uint32);

@c_import(.{ library = "sdl" })
pub const SDL_PollEvent: fn(event: ?*mut SDL_Event) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitEvent: fn(event: ?*mut SDL_Event) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitEventTimeout: fn(event: ?*mut SDL_Event, timeoutMS: Sint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PushEvent: fn(event: ?*mut SDL_Event) -> b8;

pub const SDL_EventFilter := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_Event) -> b8);

@c_import(.{ library = "sdl" })
pub const SDL_SetEventFilter: fn(filter: SDL_EventFilter, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_GetEventFilter: fn(filter: ?*mut SDL_EventFilter, userdata: ?*mut ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_AddEventWatch: fn(filter: SDL_EventFilter, userdata: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveEventWatch: fn(filter: SDL_EventFilter, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_FilterEvents: fn(filter: SDL_EventFilter, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_SetEventEnabled: fn(type: Uint32, enabled: b8);

@c_import(.{ library = "sdl" })
pub const SDL_EventEnabled: fn(type: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RegisterEvents: fn(numevents: c_int) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowFromEvent: fn(event: ?*SDL_Event) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetEventDescription: fn(event: ?*SDL_Event, buf: ?*mut u8, buflen: c_int) -> c_int;

@opaque
pub const SDL_Gamepad := struct {};

pub const SDL_GamepadType := enum open u32 {
    SDL_GAMEPAD_TYPE_UNKNOWN = 0;
    SDL_GAMEPAD_TYPE_STANDARD = 1;
    SDL_GAMEPAD_TYPE_XBOX360 = 2;
    SDL_GAMEPAD_TYPE_XBOXONE = 3;
    SDL_GAMEPAD_TYPE_PS3 = 4;
    SDL_GAMEPAD_TYPE_PS4 = 5;
    SDL_GAMEPAD_TYPE_PS5 = 6;
    SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO = 7;
    SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_LEFT = 8;
    SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_RIGHT = 9;
    SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR = 10;
    SDL_GAMEPAD_TYPE_GAMECUBE = 11;
    SDL_GAMEPAD_TYPE_STEAM = 12;
    SDL_GAMEPAD_TYPE_COUNT = 13;
};

pub const SDL_GamepadButton := enum open s32 {
    SDL_GAMEPAD_BUTTON_INVALID = -1;
    SDL_GAMEPAD_BUTTON_SOUTH = 0;
    SDL_GAMEPAD_BUTTON_EAST = 1;
    SDL_GAMEPAD_BUTTON_WEST = 2;
    SDL_GAMEPAD_BUTTON_NORTH = 3;
    SDL_GAMEPAD_BUTTON_BACK = 4;
    SDL_GAMEPAD_BUTTON_GUIDE = 5;
    SDL_GAMEPAD_BUTTON_START = 6;
    SDL_GAMEPAD_BUTTON_LEFT_STICK = 7;
    SDL_GAMEPAD_BUTTON_RIGHT_STICK = 8;
    SDL_GAMEPAD_BUTTON_LEFT_SHOULDER = 9;
    SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER = 10;
    SDL_GAMEPAD_BUTTON_DPAD_UP = 11;
    SDL_GAMEPAD_BUTTON_DPAD_DOWN = 12;
    SDL_GAMEPAD_BUTTON_DPAD_LEFT = 13;
    SDL_GAMEPAD_BUTTON_DPAD_RIGHT = 14;
    SDL_GAMEPAD_BUTTON_MISC1 = 15;
    SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1 = 16;
    SDL_GAMEPAD_BUTTON_LEFT_PADDLE1 = 17;
    SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2 = 18;
    SDL_GAMEPAD_BUTTON_LEFT_PADDLE2 = 19;
    SDL_GAMEPAD_BUTTON_TOUCHPAD = 20;
    SDL_GAMEPAD_BUTTON_MISC2 = 21;
    SDL_GAMEPAD_BUTTON_MISC3 = 22;
    SDL_GAMEPAD_BUTTON_MISC4 = 23;
    SDL_GAMEPAD_BUTTON_MISC5 = 24;
    SDL_GAMEPAD_BUTTON_MISC6 = 25;
    SDL_GAMEPAD_BUTTON_COUNT = 26;
};

pub const SDL_GamepadButtonLabel := enum open u32 {
    SDL_GAMEPAD_BUTTON_LABEL_UNKNOWN = 0;
    SDL_GAMEPAD_BUTTON_LABEL_A = 1;
    SDL_GAMEPAD_BUTTON_LABEL_B = 2;
    SDL_GAMEPAD_BUTTON_LABEL_X = 3;
    SDL_GAMEPAD_BUTTON_LABEL_Y = 4;
    SDL_GAMEPAD_BUTTON_LABEL_CROSS = 5;
    SDL_GAMEPAD_BUTTON_LABEL_CIRCLE = 6;
    SDL_GAMEPAD_BUTTON_LABEL_SQUARE = 7;
    SDL_GAMEPAD_BUTTON_LABEL_TRIANGLE = 8;
};

pub const SDL_GamepadAxis := enum open s32 {
    SDL_GAMEPAD_AXIS_INVALID = -1;
    SDL_GAMEPAD_AXIS_LEFTX = 0;
    SDL_GAMEPAD_AXIS_LEFTY = 1;
    SDL_GAMEPAD_AXIS_RIGHTX = 2;
    SDL_GAMEPAD_AXIS_RIGHTY = 3;
    SDL_GAMEPAD_AXIS_LEFT_TRIGGER = 4;
    SDL_GAMEPAD_AXIS_RIGHT_TRIGGER = 5;
    SDL_GAMEPAD_AXIS_COUNT = 6;
};

pub const SDL_GamepadCapSenseType := enum open s32 {
    SDL_GAMEPAD_CAPSENSE_INVALID = -1;
    SDL_GAMEPAD_CAPSENSE_LEFT_STICK = 0;
    SDL_GAMEPAD_CAPSENSE_RIGHT_STICK = 1;
    SDL_GAMEPAD_CAPSENSE_LEFT_GRIP = 2;
    SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP = 3;
    SDL_GAMEPAD_CAPSENSE_COUNT = 4;
};

pub const SDL_GamepadBindingType := enum open u32 {
    SDL_GAMEPAD_BINDTYPE_NONE = 0;
    SDL_GAMEPAD_BINDTYPE_BUTTON = 1;
    SDL_GAMEPAD_BINDTYPE_AXIS = 2;
    SDL_GAMEPAD_BINDTYPE_HAT = 3;
};

@c_layout
pub const SDL_GamepadBinding := struct {
    input_type: SDL_GamepadBindingType = .SDL_GAMEPAD_BINDTYPE_NONE;
    input: SDL_GamepadBinding_input;
    output_type: SDL_GamepadBindingType = .SDL_GAMEPAD_BINDTYPE_NONE;
    output: SDL_GamepadBinding_output;
};

@c_union
pub const SDL_GamepadBinding_input := union {
    button: c_int;
    axis: SDL_GamepadBinding_input_axis;
    hat: SDL_GamepadBinding_input_hat;
};

@c_layout
pub const SDL_GamepadBinding_input_axis := struct {
    axis: c_int = 0;
    axis_min: c_int = 0;
    axis_max: c_int = 0;
};

@c_layout
pub const SDL_GamepadBinding_input_hat := struct {
    hat: c_int = 0;
    hat_mask: c_int = 0;
};

@c_union
pub const SDL_GamepadBinding_output := union {
    button: SDL_GamepadButton;
    axis: SDL_GamepadBinding_output_axis;
};

@c_layout
pub const SDL_GamepadBinding_output_axis := struct {
    axis: SDL_GamepadAxis = .SDL_GAMEPAD_AXIS_LEFTX;
    axis_min: c_int = 0;
    axis_max: c_int = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_AddGamepadMapping: fn(mapping: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_AddGamepadMappingsFromIO: fn(src: ?*mut SDL_IOStream, closeio: b8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_AddGamepadMappingsFromFile: fn(file: ?*u8) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_ReloadGamepadMappings: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadMappings: fn(count: ?*mut c_int) -> ?*mut ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadMappingForGUID: fn(guid: SDL_GUID) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadMapping: fn(gamepad: ?*mut SDL_Gamepad) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGamepadMapping: fn(instance_id: SDL_JoystickID, mapping: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasGamepad: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepads: fn(count: ?*mut c_int) -> ?*mut SDL_JoystickID;

@c_import(.{ library = "sdl" })
pub const SDL_IsGamepad: fn(instance_id: SDL_JoystickID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadNameForID: fn(instance_id: SDL_JoystickID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadPathForID: fn(instance_id: SDL_JoystickID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadPlayerIndexForID: fn(instance_id: SDL_JoystickID) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadGUIDForID: fn(instance_id: SDL_JoystickID) -> SDL_GUID;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadVendorForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadProductForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadProductVersionForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadTypeForID: fn(instance_id: SDL_JoystickID) -> SDL_GamepadType;

@c_import(.{ library = "sdl" })
pub const SDL_GetRealGamepadTypeForID: fn(instance_id: SDL_JoystickID) -> SDL_GamepadType;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadMappingForID: fn(instance_id: SDL_JoystickID) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_OpenGamepad: fn(instance_id: SDL_JoystickID) -> ?*mut SDL_Gamepad;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadFromID: fn(instance_id: SDL_JoystickID) -> ?*mut SDL_Gamepad;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadFromPlayerIndex: fn(player_index: c_int) -> ?*mut SDL_Gamepad;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadProperties: fn(gamepad: ?*mut SDL_Gamepad) -> SDL_PropertiesID;

pub const SDL_PROP_GAMEPAD_CAP_MONO_LED_BOOLEAN: *u8 = "SDL.joystick.cap.mono_led";
pub const SDL_PROP_GAMEPAD_CAP_RGB_LED_BOOLEAN: *u8 = "SDL.joystick.cap.rgb_led";
pub const SDL_PROP_GAMEPAD_CAP_PLAYER_LED_BOOLEAN: *u8 = "SDL.joystick.cap.player_led";
pub const SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN: *u8 = "SDL.joystick.cap.rumble";
pub const SDL_PROP_GAMEPAD_CAP_TRIGGER_RUMBLE_BOOLEAN: *u8 = "SDL.joystick.cap.trigger_rumble";

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadID: fn(gamepad: ?*mut SDL_Gamepad) -> SDL_JoystickID;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadName: fn(gamepad: ?*mut SDL_Gamepad) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadPath: fn(gamepad: ?*mut SDL_Gamepad) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadType: fn(gamepad: ?*mut SDL_Gamepad) -> SDL_GamepadType;

@c_import(.{ library = "sdl" })
pub const SDL_GetRealGamepadType: fn(gamepad: ?*mut SDL_Gamepad) -> SDL_GamepadType;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadPlayerIndex: fn(gamepad: ?*mut SDL_Gamepad) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_SetGamepadPlayerIndex: fn(gamepad: ?*mut SDL_Gamepad, player_index: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadVendor: fn(gamepad: ?*mut SDL_Gamepad) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadProduct: fn(gamepad: ?*mut SDL_Gamepad) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadProductVersion: fn(gamepad: ?*mut SDL_Gamepad) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadFirmwareVersion: fn(gamepad: ?*mut SDL_Gamepad) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadSerial: fn(gamepad: ?*mut SDL_Gamepad) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadSteamHandle: fn(gamepad: ?*mut SDL_Gamepad) -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadConnectionState: fn(gamepad: ?*mut SDL_Gamepad) -> SDL_JoystickConnectionState;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadPowerInfo: fn(gamepad: ?*mut SDL_Gamepad, percent: ?*mut c_int) -> SDL_PowerState;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadConnected: fn(gamepad: ?*mut SDL_Gamepad) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadJoystick: fn(gamepad: ?*mut SDL_Gamepad) -> ?*mut SDL_Joystick;

@c_import(.{ library = "sdl" })
pub const SDL_SetGamepadEventsEnabled: fn(enabled: b8);

@c_import(.{ library = "sdl" })
pub const SDL_GamepadEventsEnabled: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadBindings: fn(gamepad: ?*mut SDL_Gamepad, count: ?*mut c_int) -> ?*mut ?*mut SDL_GamepadBinding;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateGamepads: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadTypeFromString: fn(str: ?*u8) -> SDL_GamepadType;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadStringForType: fn(type: SDL_GamepadType) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadAxisFromString: fn(str: ?*u8) -> SDL_GamepadAxis;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadStringForAxis: fn(axis: SDL_GamepadAxis) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadHasAxis: fn(gamepad: ?*mut SDL_Gamepad, axis: SDL_GamepadAxis) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadAxis: fn(gamepad: ?*mut SDL_Gamepad, axis: SDL_GamepadAxis) -> Sint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadButtonFromString: fn(str: ?*u8) -> SDL_GamepadButton;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadStringForButton: fn(button: SDL_GamepadButton) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadHasButton: fn(gamepad: ?*mut SDL_Gamepad, button: SDL_GamepadButton) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadButton: fn(gamepad: ?*mut SDL_Gamepad, button: SDL_GamepadButton) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadButtonLabelForType: fn(
    type: SDL_GamepadType,
    button: SDL_GamepadButton,
) -> SDL_GamepadButtonLabel;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadButtonLabel: fn(
    gamepad: ?*mut SDL_Gamepad,
    button: SDL_GamepadButton,
) -> SDL_GamepadButtonLabel;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumGamepadTouchpads: fn(gamepad: ?*mut SDL_Gamepad) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumGamepadTouchpadFingers: fn(gamepad: ?*mut SDL_Gamepad, touchpad: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadTouchpadFinger: fn(
    gamepad: ?*mut SDL_Gamepad,
    touchpad: c_int,
    finger: c_int,
    down: ?*mut b8,
    x: ?*mut c_float,
    y: ?*mut c_float,
    pressure: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadHasSensor: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_SensorType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGamepadSensorEnabled: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_SensorType, enabled: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadSensorEnabled: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_SensorType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadSensorDataRate: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_SensorType) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadSensorData: fn(
    gamepad: ?*mut SDL_Gamepad,
    type: SDL_SensorType,
    data: ?*mut c_float,
    num_values: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GamepadHasCapSense: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_GamepadCapSenseType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadCapSense: fn(gamepad: ?*mut SDL_Gamepad, type: SDL_GamepadCapSenseType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RumbleGamepad: fn(
    gamepad: ?*mut SDL_Gamepad,
    low_frequency_rumble: Uint16,
    high_frequency_rumble: Uint16,
    duration_ms: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RumbleGamepadTriggers: fn(
    gamepad: ?*mut SDL_Gamepad,
    left_rumble: Uint16,
    right_rumble: Uint16,
    duration_ms: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGamepadLED: fn(gamepad: ?*mut SDL_Gamepad, red: Uint8, green: Uint8, blue: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SendGamepadEffect: fn(gamepad: ?*mut SDL_Gamepad, data: ?*u8, size: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CloseGamepad: fn(gamepad: ?*mut SDL_Gamepad);

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadAppleSFSymbolsNameForButton: fn(gamepad: ?*mut SDL_Gamepad, button: SDL_GamepadButton) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGamepadAppleSFSymbolsNameForAxis: fn(gamepad: ?*mut SDL_Gamepad, axis: SDL_GamepadAxis) -> ?*u8;

@c_layout
pub const SDL_GUID := struct {
    data: u8[16] = .{};
};

@c_import(.{ library = "sdl" })
pub const SDL_GUIDToString: fn(guid: SDL_GUID, pszGUID: ?*mut u8, cbGUID: c_int);

@c_import(.{ library = "sdl" })
pub const SDL_StringToGUID: fn(pchGUID: ?*u8) -> SDL_GUID;

@opaque
pub const SDL_Joystick := struct {};

pub const SDL_JoystickID := Uint32;

pub const SDL_JoystickType := enum open u32 {
    SDL_JOYSTICK_TYPE_UNKNOWN = 0;
    SDL_JOYSTICK_TYPE_GAMEPAD = 1;
    SDL_JOYSTICK_TYPE_WHEEL = 2;
    SDL_JOYSTICK_TYPE_ARCADE_STICK = 3;
    SDL_JOYSTICK_TYPE_FLIGHT_STICK = 4;
    SDL_JOYSTICK_TYPE_DANCE_PAD = 5;
    SDL_JOYSTICK_TYPE_GUITAR = 6;
    SDL_JOYSTICK_TYPE_DRUM_KIT = 7;
    SDL_JOYSTICK_TYPE_ARCADE_PAD = 8;
    SDL_JOYSTICK_TYPE_THROTTLE = 9;
    SDL_JOYSTICK_TYPE_COUNT = 10;
};

pub const SDL_JoystickConnectionState := enum open s32 {
    SDL_JOYSTICK_CONNECTION_INVALID = -1;
    SDL_JOYSTICK_CONNECTION_UNKNOWN = 0;
    SDL_JOYSTICK_CONNECTION_WIRED = 1;
    SDL_JOYSTICK_CONNECTION_WIRELESS = 2;
};

pub const SDL_JOYSTICK_AXIS_MAX: c_int = 32767;
pub const SDL_JOYSTICK_AXIS_MIN: c_int = -32768;

@c_import(.{ library = "sdl" })
pub const SDL_LockJoysticks: fn();

@c_import(.{ library = "sdl" })
pub const SDL_TryLockJoysticks: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockJoysticks: fn();

@c_import(.{ library = "sdl" })
pub const SDL_HasJoystick: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoysticks: fn(count: ?*mut c_int) -> ?*mut SDL_JoystickID;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickNameForID: fn(instance_id: SDL_JoystickID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickPathForID: fn(instance_id: SDL_JoystickID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickPlayerIndexForID: fn(instance_id: SDL_JoystickID) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickGUIDForID: fn(instance_id: SDL_JoystickID) -> SDL_GUID;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickVendorForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickProductForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickProductVersionForID: fn(instance_id: SDL_JoystickID) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickTypeForID: fn(instance_id: SDL_JoystickID) -> SDL_JoystickType;

@c_import(.{ library = "sdl" })
pub const SDL_OpenJoystick: fn(instance_id: SDL_JoystickID) -> ?*mut SDL_Joystick;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickFromID: fn(instance_id: SDL_JoystickID) -> ?*mut SDL_Joystick;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickFromPlayerIndex: fn(player_index: c_int) -> ?*mut SDL_Joystick;

@c_layout
pub const SDL_VirtualJoystickTouchpadDesc := struct {
    nfingers: Uint16 = 0;
    padding: Uint16[3] = .{};
};

@c_layout
pub const SDL_VirtualJoystickSensorDesc := struct {
    type: SDL_SensorType = .SDL_SENSOR_UNKNOWN;
    rate: c_float = 0.0;
};

@c_layout
pub const SDL_VirtualJoystickDesc := struct {
    version: Uint32 = 0;
    type: Uint16 = 0;
    padding: Uint16 = 0;
    vendor_id: Uint16 = 0;
    product_id: Uint16 = 0;
    naxes: Uint16 = 0;
    nbuttons: Uint16 = 0;
    nballs: Uint16 = 0;
    nhats: Uint16 = 0;
    ntouchpads: Uint16 = 0;
    nsensors: Uint16 = 0;
    padding2: Uint16[2] = .{};
    button_mask: Uint32 = 0;
    axis_mask: Uint32 = 0;
    name: ?*u8 = .none;
    touchpads: ?*SDL_VirtualJoystickTouchpadDesc = .none;
    sensors: ?*SDL_VirtualJoystickSensorDesc = .none;
    userdata: ?*mut u8 = .none;
    Update: ?c_fn(fn(argument_0: ?*mut u8)) = .none;
    SetPlayerIndex: ?c_fn(fn(argument_0: ?*mut u8, argument_1: c_int)) = .none;
    Rumble: ?c_fn(fn(argument_0: ?*mut u8, argument_1: Uint16, argument_2: Uint16) -> b8) = .none;
    RumbleTriggers: ?c_fn(fn(argument_0: ?*mut u8, argument_1: Uint16, argument_2: Uint16) -> b8) = .none;
    SetLED: ?c_fn(fn(argument_0: ?*mut u8, argument_1: Uint8, argument_2: Uint8, argument_3: Uint8) -> b8) = .none;
    SendEffect: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: c_int) -> b8) = .none;
    SetSensorsEnabled: ?c_fn(fn(argument_0: ?*mut u8, argument_1: b8) -> b8) = .none;
    Cleanup: ?c_fn(fn(argument_0: ?*mut u8)) = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_AttachVirtualJoystick: fn(desc: ?*SDL_VirtualJoystickDesc) -> SDL_JoystickID;

@c_import(.{ library = "sdl" })
pub const SDL_DetachVirtualJoystick: fn(instance_id: SDL_JoystickID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_IsJoystickVirtual: fn(instance_id: SDL_JoystickID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickVirtualAxis: fn(joystick: ?*mut SDL_Joystick, axis: c_int, value: Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickVirtualBall: fn(joystick: ?*mut SDL_Joystick, ball: c_int, xrel: Sint16, yrel: Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickVirtualButton: fn(joystick: ?*mut SDL_Joystick, button: c_int, down: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickVirtualHat: fn(joystick: ?*mut SDL_Joystick, hat: c_int, value: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickVirtualTouchpad: fn(
    joystick: ?*mut SDL_Joystick,
    touchpad: c_int,
    finger: c_int,
    down: b8,
    x: c_float,
    y: c_float,
    pressure: c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SendJoystickVirtualSensorData: fn(
    joystick: ?*mut SDL_Joystick,
    type: SDL_SensorType,
    sensor_timestamp: Uint64,
    data: ?*c_float,
    num_values: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickProperties: fn(joystick: ?*mut SDL_Joystick) -> SDL_PropertiesID;

pub const SDL_PROP_JOYSTICK_CAP_MONO_LED_BOOLEAN: *u8 = "SDL.joystick.cap.mono_led";
pub const SDL_PROP_JOYSTICK_CAP_RGB_LED_BOOLEAN: *u8 = "SDL.joystick.cap.rgb_led";
pub const SDL_PROP_JOYSTICK_CAP_PLAYER_LED_BOOLEAN: *u8 = "SDL.joystick.cap.player_led";
pub const SDL_PROP_JOYSTICK_CAP_RUMBLE_BOOLEAN: *u8 = "SDL.joystick.cap.rumble";
pub const SDL_PROP_JOYSTICK_CAP_TRIGGER_RUMBLE_BOOLEAN: *u8 = "SDL.joystick.cap.trigger_rumble";

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickName: fn(joystick: ?*mut SDL_Joystick) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickPath: fn(joystick: ?*mut SDL_Joystick) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickPlayerIndex: fn(joystick: ?*mut SDL_Joystick) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickPlayerIndex: fn(joystick: ?*mut SDL_Joystick, player_index: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickGUID: fn(joystick: ?*mut SDL_Joystick) -> SDL_GUID;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickVendor: fn(joystick: ?*mut SDL_Joystick) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickProduct: fn(joystick: ?*mut SDL_Joystick) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickProductVersion: fn(joystick: ?*mut SDL_Joystick) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickFirmwareVersion: fn(joystick: ?*mut SDL_Joystick) -> Uint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickSerial: fn(joystick: ?*mut SDL_Joystick) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickType: fn(joystick: ?*mut SDL_Joystick) -> SDL_JoystickType;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickGUIDInfo: fn(
    guid: SDL_GUID,
    vendor: ?*mut Uint16,
    product: ?*mut Uint16,
    version: ?*mut Uint16,
    crc16: ?*mut Uint16,
);

@c_import(.{ library = "sdl" })
pub const SDL_JoystickConnected: fn(joystick: ?*mut SDL_Joystick) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickID: fn(joystick: ?*mut SDL_Joystick) -> SDL_JoystickID;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumJoystickAxes: fn(joystick: ?*mut SDL_Joystick) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumJoystickBalls: fn(joystick: ?*mut SDL_Joystick) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumJoystickHats: fn(joystick: ?*mut SDL_Joystick) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumJoystickButtons: fn(joystick: ?*mut SDL_Joystick) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickEventsEnabled: fn(enabled: b8);

@c_import(.{ library = "sdl" })
pub const SDL_JoystickEventsEnabled: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateJoysticks: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickAxis: fn(joystick: ?*mut SDL_Joystick, axis: c_int) -> Sint16;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickAxisInitialState: fn(joystick: ?*mut SDL_Joystick, axis: c_int, state: ?*mut Sint16) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickBall: fn(joystick: ?*mut SDL_Joystick, ball: c_int, dx: ?*mut c_int, dy: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickHat: fn(joystick: ?*mut SDL_Joystick, hat: c_int) -> Uint8;

pub const SDL_HAT_CENTERED: c_uint = 0;
pub const SDL_HAT_UP: c_uint = 1;
pub const SDL_HAT_RIGHT: c_uint = 2;
pub const SDL_HAT_DOWN: c_uint = 4;
pub const SDL_HAT_LEFT: c_uint = 8;
pub const SDL_HAT_RIGHTUP: c_uint = 3;
pub const SDL_HAT_RIGHTDOWN: c_uint = 6;
pub const SDL_HAT_LEFTUP: c_uint = 9;
pub const SDL_HAT_LEFTDOWN: c_uint = 12;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickButton: fn(joystick: ?*mut SDL_Joystick, button: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_JoystickHasSensor: fn(joystick: ?*mut SDL_Joystick, type: SDL_SensorType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickSensorEnabled: fn(joystick: ?*mut SDL_Joystick, type: SDL_SensorType, enabled: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_JoystickSensorEnabled: fn(joystick: ?*mut SDL_Joystick, type: SDL_SensorType) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickSensorDataRate: fn(joystick: ?*mut SDL_Joystick, type: SDL_SensorType) -> c_float;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickSensorData: fn(
    joystick: ?*mut SDL_Joystick,
    type: SDL_SensorType,
    data: ?*mut c_float,
    num_values: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RumbleJoystick: fn(
    joystick: ?*mut SDL_Joystick,
    low_frequency_rumble: Uint16,
    high_frequency_rumble: Uint16,
    duration_ms: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RumbleJoystickTriggers: fn(
    joystick: ?*mut SDL_Joystick,
    left_rumble: Uint16,
    right_rumble: Uint16,
    duration_ms: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetJoystickLED: fn(joystick: ?*mut SDL_Joystick, red: Uint8, green: Uint8, blue: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SendJoystickEffect: fn(joystick: ?*mut SDL_Joystick, data: ?*u8, size: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CloseJoystick: fn(joystick: ?*mut SDL_Joystick);

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickConnectionState: fn(joystick: ?*mut SDL_Joystick) -> SDL_JoystickConnectionState;

@c_import(.{ library = "sdl" })
pub const SDL_GetJoystickPowerInfo: fn(joystick: ?*mut SDL_Joystick, percent: ?*mut c_int) -> SDL_PowerState;

pub const SDL_PowerState := enum open s32 {
    SDL_POWERSTATE_ERROR = -1;
    SDL_POWERSTATE_UNKNOWN = 0;
    SDL_POWERSTATE_ON_BATTERY = 1;
    SDL_POWERSTATE_NO_BATTERY = 2;
    SDL_POWERSTATE_CHARGING = 3;
    SDL_POWERSTATE_CHARGED = 4;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetPowerInfo: fn(seconds: ?*mut c_int, percent: ?*mut c_int) -> SDL_PowerState;

@opaque
pub const SDL_Sensor := struct {};

pub const SDL_SensorID := Uint32;
pub const SDL_STANDARD_GRAVITY: c_float = 9.80665;

pub const SDL_SensorType := enum open s32 {
    SDL_SENSOR_INVALID = -1;
    SDL_SENSOR_UNKNOWN = 0;
    SDL_SENSOR_ACCEL = 1;
    SDL_SENSOR_GYRO = 2;
    SDL_SENSOR_ACCEL_L = 3;
    SDL_SENSOR_GYRO_L = 4;
    SDL_SENSOR_ACCEL_R = 5;
    SDL_SENSOR_GYRO_R = 6;
    SDL_SENSOR_COUNT = 7;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetSensors: fn(count: ?*mut c_int) -> ?*mut SDL_SensorID;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorNameForID: fn(instance_id: SDL_SensorID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorTypeForID: fn(instance_id: SDL_SensorID) -> SDL_SensorType;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorNonPortableTypeForID: fn(instance_id: SDL_SensorID) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_OpenSensor: fn(instance_id: SDL_SensorID) -> ?*mut SDL_Sensor;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorFromID: fn(instance_id: SDL_SensorID) -> ?*mut SDL_Sensor;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorProperties: fn(sensor: ?*mut SDL_Sensor) -> SDL_PropertiesID;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorName: fn(sensor: ?*mut SDL_Sensor) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorType: fn(sensor: ?*mut SDL_Sensor) -> SDL_SensorType;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorNonPortableType: fn(sensor: ?*mut SDL_Sensor) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorID: fn(sensor: ?*mut SDL_Sensor) -> SDL_SensorID;

@c_import(.{ library = "sdl" })
pub const SDL_GetSensorData: fn(sensor: ?*mut SDL_Sensor, data: ?*mut c_float, num_values: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CloseSensor: fn(sensor: ?*mut SDL_Sensor);

@c_import(.{ library = "sdl" })
pub const SDL_UpdateSensors: fn();

pub const SDL_KeyboardID := Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_HasKeyboard: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyboards: fn(count: ?*mut c_int) -> ?*mut SDL_KeyboardID;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyboardNameForID: fn(instance_id: SDL_KeyboardID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyboardFocus: fn() -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyboardState: fn(numkeys: ?*mut c_int) -> ?*b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResetKeyboard: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GetModState: fn() -> SDL_Keymod;

@c_import(.{ library = "sdl" })
pub const SDL_SetModState: fn(modstate: SDL_Keymod);

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyFromScancode: fn(scancode: SDL_Scancode, modstate: SDL_Keymod, key_event: b8) -> SDL_Keycode;

@c_import(.{ library = "sdl" })
pub const SDL_GetScancodeFromKey: fn(key: SDL_Keycode, modstate: ?*mut SDL_Keymod) -> SDL_Scancode;

@c_import(.{ library = "sdl" })
pub const SDL_SetScancodeName: fn(scancode: SDL_Scancode, name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetScancodeName: fn(scancode: SDL_Scancode) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetScancodeFromName: fn(name: ?*u8) -> SDL_Scancode;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyName: fn(key: SDL_Keycode) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetKeyFromName: fn(name: ?*u8) -> SDL_Keycode;

@c_import(.{ library = "sdl" })
pub const SDL_StartTextInput: fn(window: ?*mut SDL_Window) -> b8;

pub const SDL_TextInputType := enum open u32 {
    SDL_TEXTINPUT_TYPE_TEXT = 0;
    SDL_TEXTINPUT_TYPE_TEXT_NAME = 1;
    SDL_TEXTINPUT_TYPE_TEXT_EMAIL = 2;
    SDL_TEXTINPUT_TYPE_TEXT_USERNAME = 3;
    SDL_TEXTINPUT_TYPE_TEXT_PASSWORD_HIDDEN = 4;
    SDL_TEXTINPUT_TYPE_TEXT_PASSWORD_VISIBLE = 5;
    SDL_TEXTINPUT_TYPE_NUMBER = 6;
    SDL_TEXTINPUT_TYPE_NUMBER_PASSWORD_HIDDEN = 7;
    SDL_TEXTINPUT_TYPE_NUMBER_PASSWORD_VISIBLE = 8;
};

pub const SDL_Capitalization := enum open u32 {
    SDL_CAPITALIZE_NONE = 0;
    SDL_CAPITALIZE_SENTENCES = 1;
    SDL_CAPITALIZE_WORDS = 2;
    SDL_CAPITALIZE_LETTERS = 3;
};

@c_import(.{ library = "sdl" })
pub const SDL_StartTextInputWithProperties: fn(window: ?*mut SDL_Window, props: SDL_PropertiesID) -> b8;

pub const SDL_PROP_TEXTINPUT_TYPE_NUMBER: *u8 = "SDL.textinput.type";
pub const SDL_PROP_TEXTINPUT_CAPITALIZATION_NUMBER: *u8 = "SDL.textinput.capitalization";
pub const SDL_PROP_TEXTINPUT_AUTOCORRECT_BOOLEAN: *u8 = "SDL.textinput.autocorrect";
pub const SDL_PROP_TEXTINPUT_MULTILINE_BOOLEAN: *u8 = "SDL.textinput.multiline";
pub const SDL_PROP_TEXTINPUT_TITLE_STRING: *u8 = "SDL.textinput.title";
pub const SDL_PROP_TEXTINPUT_PLACEHOLDER_STRING: *u8 = "SDL.textinput.placeholder";
pub const SDL_PROP_TEXTINPUT_DEFAULT_TEXT_STRING: *u8 = "SDL.textinput.default_text";
pub const SDL_PROP_TEXTINPUT_MAX_LENGTH_NUMBER: *u8 = "SDL.textinput.max_length";
pub const SDL_PROP_TEXTINPUT_ANDROID_INPUTTYPE_NUMBER: *u8 = "SDL.textinput.android.inputtype";
pub const SDL_PROP_TEXTINPUT_OPENHARMONY_INPUTTYPE_NUMBER: *u8 = "SDL.textinput.openharmony.inputtype";

@c_import(.{ library = "sdl" })
pub const SDL_TextInputActive: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StopTextInput: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClearComposition: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextInputArea: fn(window: ?*mut SDL_Window, rect: ?*SDL_Rect, cursor: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextInputArea: fn(window: ?*mut SDL_Window, rect: ?*mut SDL_Rect, cursor: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HasScreenKeyboardSupport: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ScreenKeyboardShown: fn(window: ?*mut SDL_Window) -> b8;

pub const SDL_Keycode := Uint32;
pub const SDLK_EXTENDED_MASK: c_uint = 536870912;
pub const SDLK_SCANCODE_MASK: c_uint = 1073741824;
pub const SDLK_UNKNOWN: c_uint = 0;
pub const SDLK_RETURN: c_uint = 13;
pub const SDLK_ESCAPE: c_uint = 27;
pub const SDLK_BACKSPACE: c_uint = 8;
pub const SDLK_TAB: c_uint = 9;
pub const SDLK_SPACE: c_uint = 32;
pub const SDLK_EXCLAIM: c_uint = 33;
pub const SDLK_DBLAPOSTROPHE: c_uint = 34;
pub const SDLK_HASH: c_uint = 35;
pub const SDLK_DOLLAR: c_uint = 36;
pub const SDLK_PERCENT: c_uint = 37;
pub const SDLK_AMPERSAND: c_uint = 38;
pub const SDLK_APOSTROPHE: c_uint = 39;
pub const SDLK_LEFTPAREN: c_uint = 40;
pub const SDLK_RIGHTPAREN: c_uint = 41;
pub const SDLK_ASTERISK: c_uint = 42;
pub const SDLK_PLUS: c_uint = 43;
pub const SDLK_COMMA: c_uint = 44;
pub const SDLK_MINUS: c_uint = 45;
pub const SDLK_PERIOD: c_uint = 46;
pub const SDLK_SLASH: c_uint = 47;
pub const SDLK_0: c_uint = 48;
pub const SDLK_1: c_uint = 49;
pub const SDLK_2: c_uint = 50;
pub const SDLK_3: c_uint = 51;
pub const SDLK_4: c_uint = 52;
pub const SDLK_5: c_uint = 53;
pub const SDLK_6: c_uint = 54;
pub const SDLK_7: c_uint = 55;
pub const SDLK_8: c_uint = 56;
pub const SDLK_9: c_uint = 57;
pub const SDLK_COLON: c_uint = 58;
pub const SDLK_SEMICOLON: c_uint = 59;
pub const SDLK_LESS: c_uint = 60;
pub const SDLK_EQUALS: c_uint = 61;
pub const SDLK_GREATER: c_uint = 62;
pub const SDLK_QUESTION: c_uint = 63;
pub const SDLK_AT: c_uint = 64;
pub const SDLK_LEFTBRACKET: c_uint = 91;
pub const SDLK_BACKSLASH: c_uint = 92;
pub const SDLK_RIGHTBRACKET: c_uint = 93;
pub const SDLK_CARET: c_uint = 94;
pub const SDLK_UNDERSCORE: c_uint = 95;
pub const SDLK_GRAVE: c_uint = 96;
pub const SDLK_A: c_uint = 97;
pub const SDLK_B: c_uint = 98;
pub const SDLK_C: c_uint = 99;
pub const SDLK_D: c_uint = 100;
pub const SDLK_E: c_uint = 101;
pub const SDLK_F: c_uint = 102;
pub const SDLK_G: c_uint = 103;
pub const SDLK_H: c_uint = 104;
pub const SDLK_I: c_uint = 105;
pub const SDLK_J: c_uint = 106;
pub const SDLK_K: c_uint = 107;
pub const SDLK_L: c_uint = 108;
pub const SDLK_M: c_uint = 109;
pub const SDLK_N: c_uint = 110;
pub const SDLK_O: c_uint = 111;
pub const SDLK_P: c_uint = 112;
pub const SDLK_Q: c_uint = 113;
pub const SDLK_R: c_uint = 114;
pub const SDLK_S: c_uint = 115;
pub const SDLK_T: c_uint = 116;
pub const SDLK_U: c_uint = 117;
pub const SDLK_V: c_uint = 118;
pub const SDLK_W: c_uint = 119;
pub const SDLK_X: c_uint = 120;
pub const SDLK_Y: c_uint = 121;
pub const SDLK_Z: c_uint = 122;
pub const SDLK_LEFTBRACE: c_uint = 123;
pub const SDLK_PIPE: c_uint = 124;
pub const SDLK_RIGHTBRACE: c_uint = 125;
pub const SDLK_TILDE: c_uint = 126;
pub const SDLK_DELETE: c_uint = 127;
pub const SDLK_PLUSMINUS: c_uint = 177;
pub const SDLK_CAPSLOCK: c_uint = 1073741881;
pub const SDLK_F1: c_uint = 1073741882;
pub const SDLK_F2: c_uint = 1073741883;
pub const SDLK_F3: c_uint = 1073741884;
pub const SDLK_F4: c_uint = 1073741885;
pub const SDLK_F5: c_uint = 1073741886;
pub const SDLK_F6: c_uint = 1073741887;
pub const SDLK_F7: c_uint = 1073741888;
pub const SDLK_F8: c_uint = 1073741889;
pub const SDLK_F9: c_uint = 1073741890;
pub const SDLK_F10: c_uint = 1073741891;
pub const SDLK_F11: c_uint = 1073741892;
pub const SDLK_F12: c_uint = 1073741893;
pub const SDLK_PRINTSCREEN: c_uint = 1073741894;
pub const SDLK_SCROLLLOCK: c_uint = 1073741895;
pub const SDLK_PAUSE: c_uint = 1073741896;
pub const SDLK_INSERT: c_uint = 1073741897;
pub const SDLK_HOME: c_uint = 1073741898;
pub const SDLK_PAGEUP: c_uint = 1073741899;
pub const SDLK_END: c_uint = 1073741901;
pub const SDLK_PAGEDOWN: c_uint = 1073741902;
pub const SDLK_RIGHT: c_uint = 1073741903;
pub const SDLK_LEFT: c_uint = 1073741904;
pub const SDLK_DOWN: c_uint = 1073741905;
pub const SDLK_UP: c_uint = 1073741906;
pub const SDLK_NUMLOCKCLEAR: c_uint = 1073741907;
pub const SDLK_KP_DIVIDE: c_uint = 1073741908;
pub const SDLK_KP_MULTIPLY: c_uint = 1073741909;
pub const SDLK_KP_MINUS: c_uint = 1073741910;
pub const SDLK_KP_PLUS: c_uint = 1073741911;
pub const SDLK_KP_ENTER: c_uint = 1073741912;
pub const SDLK_KP_1: c_uint = 1073741913;
pub const SDLK_KP_2: c_uint = 1073741914;
pub const SDLK_KP_3: c_uint = 1073741915;
pub const SDLK_KP_4: c_uint = 1073741916;
pub const SDLK_KP_5: c_uint = 1073741917;
pub const SDLK_KP_6: c_uint = 1073741918;
pub const SDLK_KP_7: c_uint = 1073741919;
pub const SDLK_KP_8: c_uint = 1073741920;
pub const SDLK_KP_9: c_uint = 1073741921;
pub const SDLK_KP_0: c_uint = 1073741922;
pub const SDLK_KP_PERIOD: c_uint = 1073741923;
pub const SDLK_APPLICATION: c_uint = 1073741925;
pub const SDLK_POWER: c_uint = 1073741926;
pub const SDLK_KP_EQUALS: c_uint = 1073741927;
pub const SDLK_F13: c_uint = 1073741928;
pub const SDLK_F14: c_uint = 1073741929;
pub const SDLK_F15: c_uint = 1073741930;
pub const SDLK_F16: c_uint = 1073741931;
pub const SDLK_F17: c_uint = 1073741932;
pub const SDLK_F18: c_uint = 1073741933;
pub const SDLK_F19: c_uint = 1073741934;
pub const SDLK_F20: c_uint = 1073741935;
pub const SDLK_F21: c_uint = 1073741936;
pub const SDLK_F22: c_uint = 1073741937;
pub const SDLK_F23: c_uint = 1073741938;
pub const SDLK_F24: c_uint = 1073741939;
pub const SDLK_EXECUTE: c_uint = 1073741940;
pub const SDLK_HELP: c_uint = 1073741941;
pub const SDLK_MENU: c_uint = 1073741942;
pub const SDLK_SELECT: c_uint = 1073741943;
pub const SDLK_STOP: c_uint = 1073741944;
pub const SDLK_AGAIN: c_uint = 1073741945;
pub const SDLK_UNDO: c_uint = 1073741946;
pub const SDLK_CUT: c_uint = 1073741947;
pub const SDLK_COPY: c_uint = 1073741948;
pub const SDLK_PASTE: c_uint = 1073741949;
pub const SDLK_FIND: c_uint = 1073741950;
pub const SDLK_MUTE: c_uint = 1073741951;
pub const SDLK_VOLUMEUP: c_uint = 1073741952;
pub const SDLK_VOLUMEDOWN: c_uint = 1073741953;
pub const SDLK_KP_COMMA: c_uint = 1073741957;
pub const SDLK_KP_EQUALSAS400: c_uint = 1073741958;
pub const SDLK_ALTERASE: c_uint = 1073741977;
pub const SDLK_SYSREQ: c_uint = 1073741978;
pub const SDLK_CANCEL: c_uint = 1073741979;
pub const SDLK_CLEAR: c_uint = 1073741980;
pub const SDLK_PRIOR: c_uint = 1073741981;
pub const SDLK_RETURN2: c_uint = 1073741982;
pub const SDLK_SEPARATOR: c_uint = 1073741983;
pub const SDLK_OUT: c_uint = 1073741984;
pub const SDLK_OPER: c_uint = 1073741985;
pub const SDLK_CLEARAGAIN: c_uint = 1073741986;
pub const SDLK_CRSEL: c_uint = 1073741987;
pub const SDLK_EXSEL: c_uint = 1073741988;
pub const SDLK_FRONT: c_uint = 1073741989;
pub const SDLK_KP_00: c_uint = 1073742000;
pub const SDLK_KP_000: c_uint = 1073742001;
pub const SDLK_THOUSANDSSEPARATOR: c_uint = 1073742002;
pub const SDLK_DECIMALSEPARATOR: c_uint = 1073742003;
pub const SDLK_CURRENCYUNIT: c_uint = 1073742004;
pub const SDLK_CURRENCYSUBUNIT: c_uint = 1073742005;
pub const SDLK_KP_LEFTPAREN: c_uint = 1073742006;
pub const SDLK_KP_RIGHTPAREN: c_uint = 1073742007;
pub const SDLK_KP_LEFTBRACE: c_uint = 1073742008;
pub const SDLK_KP_RIGHTBRACE: c_uint = 1073742009;
pub const SDLK_KP_TAB: c_uint = 1073742010;
pub const SDLK_KP_BACKSPACE: c_uint = 1073742011;
pub const SDLK_KP_A: c_uint = 1073742012;
pub const SDLK_KP_B: c_uint = 1073742013;
pub const SDLK_KP_C: c_uint = 1073742014;
pub const SDLK_KP_D: c_uint = 1073742015;
pub const SDLK_KP_E: c_uint = 1073742016;
pub const SDLK_KP_F: c_uint = 1073742017;
pub const SDLK_KP_XOR: c_uint = 1073742018;
pub const SDLK_KP_POWER: c_uint = 1073742019;
pub const SDLK_KP_PERCENT: c_uint = 1073742020;
pub const SDLK_KP_LESS: c_uint = 1073742021;
pub const SDLK_KP_GREATER: c_uint = 1073742022;
pub const SDLK_KP_AMPERSAND: c_uint = 1073742023;
pub const SDLK_KP_DBLAMPERSAND: c_uint = 1073742024;
pub const SDLK_KP_VERTICALBAR: c_uint = 1073742025;
pub const SDLK_KP_DBLVERTICALBAR: c_uint = 1073742026;
pub const SDLK_KP_COLON: c_uint = 1073742027;
pub const SDLK_KP_HASH: c_uint = 1073742028;
pub const SDLK_KP_SPACE: c_uint = 1073742029;
pub const SDLK_KP_AT: c_uint = 1073742030;
pub const SDLK_KP_EXCLAM: c_uint = 1073742031;
pub const SDLK_KP_MEMSTORE: c_uint = 1073742032;
pub const SDLK_KP_MEMRECALL: c_uint = 1073742033;
pub const SDLK_KP_MEMCLEAR: c_uint = 1073742034;
pub const SDLK_KP_MEMADD: c_uint = 1073742035;
pub const SDLK_KP_MEMSUBTRACT: c_uint = 1073742036;
pub const SDLK_KP_MEMMULTIPLY: c_uint = 1073742037;
pub const SDLK_KP_MEMDIVIDE: c_uint = 1073742038;
pub const SDLK_KP_PLUSMINUS: c_uint = 1073742039;
pub const SDLK_KP_CLEAR: c_uint = 1073742040;
pub const SDLK_KP_CLEARENTRY: c_uint = 1073742041;
pub const SDLK_KP_BINARY: c_uint = 1073742042;
pub const SDLK_KP_OCTAL: c_uint = 1073742043;
pub const SDLK_KP_DECIMAL: c_uint = 1073742044;
pub const SDLK_KP_HEXADECIMAL: c_uint = 1073742045;
pub const SDLK_LCTRL: c_uint = 1073742048;
pub const SDLK_LSHIFT: c_uint = 1073742049;
pub const SDLK_LALT: c_uint = 1073742050;
pub const SDLK_LGUI: c_uint = 1073742051;
pub const SDLK_RCTRL: c_uint = 1073742052;
pub const SDLK_RSHIFT: c_uint = 1073742053;
pub const SDLK_RALT: c_uint = 1073742054;
pub const SDLK_RGUI: c_uint = 1073742055;
pub const SDLK_MODE: c_uint = 1073742081;
pub const SDLK_SLEEP: c_uint = 1073742082;
pub const SDLK_WAKE: c_uint = 1073742083;
pub const SDLK_CHANNEL_INCREMENT: c_uint = 1073742084;
pub const SDLK_CHANNEL_DECREMENT: c_uint = 1073742085;
pub const SDLK_MEDIA_PLAY: c_uint = 1073742086;
pub const SDLK_MEDIA_PAUSE: c_uint = 1073742087;
pub const SDLK_MEDIA_RECORD: c_uint = 1073742088;
pub const SDLK_MEDIA_FAST_FORWARD: c_uint = 1073742089;
pub const SDLK_MEDIA_REWIND: c_uint = 1073742090;
pub const SDLK_MEDIA_NEXT_TRACK: c_uint = 1073742091;
pub const SDLK_MEDIA_PREVIOUS_TRACK: c_uint = 1073742092;
pub const SDLK_MEDIA_STOP: c_uint = 1073742093;
pub const SDLK_MEDIA_EJECT: c_uint = 1073742094;
pub const SDLK_MEDIA_PLAY_PAUSE: c_uint = 1073742095;
pub const SDLK_MEDIA_SELECT: c_uint = 1073742096;
pub const SDLK_AC_NEW: c_uint = 1073742097;
pub const SDLK_AC_OPEN: c_uint = 1073742098;
pub const SDLK_AC_CLOSE: c_uint = 1073742099;
pub const SDLK_AC_EXIT: c_uint = 1073742100;
pub const SDLK_AC_SAVE: c_uint = 1073742101;
pub const SDLK_AC_PRINT: c_uint = 1073742102;
pub const SDLK_AC_PROPERTIES: c_uint = 1073742103;
pub const SDLK_AC_SEARCH: c_uint = 1073742104;
pub const SDLK_AC_HOME: c_uint = 1073742105;
pub const SDLK_AC_BACK: c_uint = 1073742106;
pub const SDLK_AC_FORWARD: c_uint = 1073742107;
pub const SDLK_AC_STOP: c_uint = 1073742108;
pub const SDLK_AC_REFRESH: c_uint = 1073742109;
pub const SDLK_AC_BOOKMARKS: c_uint = 1073742110;
pub const SDLK_SOFTLEFT: c_uint = 1073742111;
pub const SDLK_SOFTRIGHT: c_uint = 1073742112;
pub const SDLK_CALL: c_uint = 1073742113;
pub const SDLK_ENDCALL: c_uint = 1073742114;
pub const SDLK_LEFT_TAB: c_uint = 536870913;
pub const SDLK_LEVEL5_SHIFT: c_uint = 536870914;
pub const SDLK_MULTI_KEY_COMPOSE: c_uint = 536870915;
pub const SDLK_LMETA: c_uint = 536870916;
pub const SDLK_RMETA: c_uint = 536870917;
pub const SDLK_LHYPER: c_uint = 536870918;
pub const SDLK_RHYPER: c_uint = 536870919;
pub const SDL_Keymod := Uint16;
pub const SDL_KMOD_NONE: c_uint = 0;
pub const SDL_KMOD_LSHIFT: c_uint = 1;
pub const SDL_KMOD_RSHIFT: c_uint = 2;
pub const SDL_KMOD_LEVEL5: c_uint = 4;
pub const SDL_KMOD_LCTRL: c_uint = 64;
pub const SDL_KMOD_RCTRL: c_uint = 128;
pub const SDL_KMOD_LALT: c_uint = 256;
pub const SDL_KMOD_RALT: c_uint = 512;
pub const SDL_KMOD_LGUI: c_uint = 1024;
pub const SDL_KMOD_RGUI: c_uint = 2048;
pub const SDL_KMOD_NUM: c_uint = 4096;
pub const SDL_KMOD_CAPS: c_uint = 8192;
pub const SDL_KMOD_MODE: c_uint = 16384;
pub const SDL_KMOD_SCROLL: c_uint = 32768;
pub const SDL_KMOD_CTRL: c_uint = 192;
pub const SDL_KMOD_SHIFT: c_uint = 3;
pub const SDL_KMOD_ALT: c_uint = 768;
pub const SDL_KMOD_GUI: c_uint = 3072;

pub const SDL_Scancode := enum open u32 {
    SDL_SCANCODE_UNKNOWN = 0;
    SDL_SCANCODE_A = 4;
    SDL_SCANCODE_B = 5;
    SDL_SCANCODE_C = 6;
    SDL_SCANCODE_D = 7;
    SDL_SCANCODE_E = 8;
    SDL_SCANCODE_F = 9;
    SDL_SCANCODE_G = 10;
    SDL_SCANCODE_H = 11;
    SDL_SCANCODE_I = 12;
    SDL_SCANCODE_J = 13;
    SDL_SCANCODE_K = 14;
    SDL_SCANCODE_L = 15;
    SDL_SCANCODE_M = 16;
    SDL_SCANCODE_N = 17;
    SDL_SCANCODE_O = 18;
    SDL_SCANCODE_P = 19;
    SDL_SCANCODE_Q = 20;
    SDL_SCANCODE_R = 21;
    SDL_SCANCODE_S = 22;
    SDL_SCANCODE_T = 23;
    SDL_SCANCODE_U = 24;
    SDL_SCANCODE_V = 25;
    SDL_SCANCODE_W = 26;
    SDL_SCANCODE_X = 27;
    SDL_SCANCODE_Y = 28;
    SDL_SCANCODE_Z = 29;
    SDL_SCANCODE_1 = 30;
    SDL_SCANCODE_2 = 31;
    SDL_SCANCODE_3 = 32;
    SDL_SCANCODE_4 = 33;
    SDL_SCANCODE_5 = 34;
    SDL_SCANCODE_6 = 35;
    SDL_SCANCODE_7 = 36;
    SDL_SCANCODE_8 = 37;
    SDL_SCANCODE_9 = 38;
    SDL_SCANCODE_0 = 39;
    SDL_SCANCODE_RETURN = 40;
    SDL_SCANCODE_ESCAPE = 41;
    SDL_SCANCODE_BACKSPACE = 42;
    SDL_SCANCODE_TAB = 43;
    SDL_SCANCODE_SPACE = 44;
    SDL_SCANCODE_MINUS = 45;
    SDL_SCANCODE_EQUALS = 46;
    SDL_SCANCODE_LEFTBRACKET = 47;
    SDL_SCANCODE_RIGHTBRACKET = 48;
    SDL_SCANCODE_BACKSLASH = 49;
    SDL_SCANCODE_NONUSHASH = 50;
    SDL_SCANCODE_SEMICOLON = 51;
    SDL_SCANCODE_APOSTROPHE = 52;
    SDL_SCANCODE_GRAVE = 53;
    SDL_SCANCODE_COMMA = 54;
    SDL_SCANCODE_PERIOD = 55;
    SDL_SCANCODE_SLASH = 56;
    SDL_SCANCODE_CAPSLOCK = 57;
    SDL_SCANCODE_F1 = 58;
    SDL_SCANCODE_F2 = 59;
    SDL_SCANCODE_F3 = 60;
    SDL_SCANCODE_F4 = 61;
    SDL_SCANCODE_F5 = 62;
    SDL_SCANCODE_F6 = 63;
    SDL_SCANCODE_F7 = 64;
    SDL_SCANCODE_F8 = 65;
    SDL_SCANCODE_F9 = 66;
    SDL_SCANCODE_F10 = 67;
    SDL_SCANCODE_F11 = 68;
    SDL_SCANCODE_F12 = 69;
    SDL_SCANCODE_PRINTSCREEN = 70;
    SDL_SCANCODE_SCROLLLOCK = 71;
    SDL_SCANCODE_PAUSE = 72;
    SDL_SCANCODE_INSERT = 73;
    SDL_SCANCODE_HOME = 74;
    SDL_SCANCODE_PAGEUP = 75;
    SDL_SCANCODE_DELETE = 76;
    SDL_SCANCODE_END = 77;
    SDL_SCANCODE_PAGEDOWN = 78;
    SDL_SCANCODE_RIGHT = 79;
    SDL_SCANCODE_LEFT = 80;
    SDL_SCANCODE_DOWN = 81;
    SDL_SCANCODE_UP = 82;
    SDL_SCANCODE_NUMLOCKCLEAR = 83;
    SDL_SCANCODE_KP_DIVIDE = 84;
    SDL_SCANCODE_KP_MULTIPLY = 85;
    SDL_SCANCODE_KP_MINUS = 86;
    SDL_SCANCODE_KP_PLUS = 87;
    SDL_SCANCODE_KP_ENTER = 88;
    SDL_SCANCODE_KP_1 = 89;
    SDL_SCANCODE_KP_2 = 90;
    SDL_SCANCODE_KP_3 = 91;
    SDL_SCANCODE_KP_4 = 92;
    SDL_SCANCODE_KP_5 = 93;
    SDL_SCANCODE_KP_6 = 94;
    SDL_SCANCODE_KP_7 = 95;
    SDL_SCANCODE_KP_8 = 96;
    SDL_SCANCODE_KP_9 = 97;
    SDL_SCANCODE_KP_0 = 98;
    SDL_SCANCODE_KP_PERIOD = 99;
    SDL_SCANCODE_NONUSBACKSLASH = 100;
    SDL_SCANCODE_APPLICATION = 101;
    SDL_SCANCODE_POWER = 102;
    SDL_SCANCODE_KP_EQUALS = 103;
    SDL_SCANCODE_F13 = 104;
    SDL_SCANCODE_F14 = 105;
    SDL_SCANCODE_F15 = 106;
    SDL_SCANCODE_F16 = 107;
    SDL_SCANCODE_F17 = 108;
    SDL_SCANCODE_F18 = 109;
    SDL_SCANCODE_F19 = 110;
    SDL_SCANCODE_F20 = 111;
    SDL_SCANCODE_F21 = 112;
    SDL_SCANCODE_F22 = 113;
    SDL_SCANCODE_F23 = 114;
    SDL_SCANCODE_F24 = 115;
    SDL_SCANCODE_EXECUTE = 116;
    SDL_SCANCODE_HELP = 117;
    SDL_SCANCODE_MENU = 118;
    SDL_SCANCODE_SELECT = 119;
    SDL_SCANCODE_STOP = 120;
    SDL_SCANCODE_AGAIN = 121;
    SDL_SCANCODE_UNDO = 122;
    SDL_SCANCODE_CUT = 123;
    SDL_SCANCODE_COPY = 124;
    SDL_SCANCODE_PASTE = 125;
    SDL_SCANCODE_FIND = 126;
    SDL_SCANCODE_MUTE = 127;
    SDL_SCANCODE_VOLUMEUP = 128;
    SDL_SCANCODE_VOLUMEDOWN = 129;
    SDL_SCANCODE_KP_COMMA = 133;
    SDL_SCANCODE_KP_EQUALSAS400 = 134;
    SDL_SCANCODE_INTERNATIONAL1 = 135;
    SDL_SCANCODE_INTERNATIONAL2 = 136;
    SDL_SCANCODE_INTERNATIONAL3 = 137;
    SDL_SCANCODE_INTERNATIONAL4 = 138;
    SDL_SCANCODE_INTERNATIONAL5 = 139;
    SDL_SCANCODE_INTERNATIONAL6 = 140;
    SDL_SCANCODE_INTERNATIONAL7 = 141;
    SDL_SCANCODE_INTERNATIONAL8 = 142;
    SDL_SCANCODE_INTERNATIONAL9 = 143;
    SDL_SCANCODE_LANG1 = 144;
    SDL_SCANCODE_LANG2 = 145;
    SDL_SCANCODE_LANG3 = 146;
    SDL_SCANCODE_LANG4 = 147;
    SDL_SCANCODE_LANG5 = 148;
    SDL_SCANCODE_LANG6 = 149;
    SDL_SCANCODE_LANG7 = 150;
    SDL_SCANCODE_LANG8 = 151;
    SDL_SCANCODE_LANG9 = 152;
    SDL_SCANCODE_ALTERASE = 153;
    SDL_SCANCODE_SYSREQ = 154;
    SDL_SCANCODE_CANCEL = 155;
    SDL_SCANCODE_CLEAR = 156;
    SDL_SCANCODE_PRIOR = 157;
    SDL_SCANCODE_RETURN2 = 158;
    SDL_SCANCODE_SEPARATOR = 159;
    SDL_SCANCODE_OUT = 160;
    SDL_SCANCODE_OPER = 161;
    SDL_SCANCODE_CLEARAGAIN = 162;
    SDL_SCANCODE_CRSEL = 163;
    SDL_SCANCODE_EXSEL = 164;
    SDL_SCANCODE_FRONT = 165;
    SDL_SCANCODE_KP_00 = 176;
    SDL_SCANCODE_KP_000 = 177;
    SDL_SCANCODE_THOUSANDSSEPARATOR = 178;
    SDL_SCANCODE_DECIMALSEPARATOR = 179;
    SDL_SCANCODE_CURRENCYUNIT = 180;
    SDL_SCANCODE_CURRENCYSUBUNIT = 181;
    SDL_SCANCODE_KP_LEFTPAREN = 182;
    SDL_SCANCODE_KP_RIGHTPAREN = 183;
    SDL_SCANCODE_KP_LEFTBRACE = 184;
    SDL_SCANCODE_KP_RIGHTBRACE = 185;
    SDL_SCANCODE_KP_TAB = 186;
    SDL_SCANCODE_KP_BACKSPACE = 187;
    SDL_SCANCODE_KP_A = 188;
    SDL_SCANCODE_KP_B = 189;
    SDL_SCANCODE_KP_C = 190;
    SDL_SCANCODE_KP_D = 191;
    SDL_SCANCODE_KP_E = 192;
    SDL_SCANCODE_KP_F = 193;
    SDL_SCANCODE_KP_XOR = 194;
    SDL_SCANCODE_KP_POWER = 195;
    SDL_SCANCODE_KP_PERCENT = 196;
    SDL_SCANCODE_KP_LESS = 197;
    SDL_SCANCODE_KP_GREATER = 198;
    SDL_SCANCODE_KP_AMPERSAND = 199;
    SDL_SCANCODE_KP_DBLAMPERSAND = 200;
    SDL_SCANCODE_KP_VERTICALBAR = 201;
    SDL_SCANCODE_KP_DBLVERTICALBAR = 202;
    SDL_SCANCODE_KP_COLON = 203;
    SDL_SCANCODE_KP_HASH = 204;
    SDL_SCANCODE_KP_SPACE = 205;
    SDL_SCANCODE_KP_AT = 206;
    SDL_SCANCODE_KP_EXCLAM = 207;
    SDL_SCANCODE_KP_MEMSTORE = 208;
    SDL_SCANCODE_KP_MEMRECALL = 209;
    SDL_SCANCODE_KP_MEMCLEAR = 210;
    SDL_SCANCODE_KP_MEMADD = 211;
    SDL_SCANCODE_KP_MEMSUBTRACT = 212;
    SDL_SCANCODE_KP_MEMMULTIPLY = 213;
    SDL_SCANCODE_KP_MEMDIVIDE = 214;
    SDL_SCANCODE_KP_PLUSMINUS = 215;
    SDL_SCANCODE_KP_CLEAR = 216;
    SDL_SCANCODE_KP_CLEARENTRY = 217;
    SDL_SCANCODE_KP_BINARY = 218;
    SDL_SCANCODE_KP_OCTAL = 219;
    SDL_SCANCODE_KP_DECIMAL = 220;
    SDL_SCANCODE_KP_HEXADECIMAL = 221;
    SDL_SCANCODE_LCTRL = 224;
    SDL_SCANCODE_LSHIFT = 225;
    SDL_SCANCODE_LALT = 226;
    SDL_SCANCODE_LGUI = 227;
    SDL_SCANCODE_RCTRL = 228;
    SDL_SCANCODE_RSHIFT = 229;
    SDL_SCANCODE_RALT = 230;
    SDL_SCANCODE_RGUI = 231;
    SDL_SCANCODE_MODE = 257;
    SDL_SCANCODE_SLEEP = 258;
    SDL_SCANCODE_WAKE = 259;
    SDL_SCANCODE_CHANNEL_INCREMENT = 260;
    SDL_SCANCODE_CHANNEL_DECREMENT = 261;
    SDL_SCANCODE_MEDIA_PLAY = 262;
    SDL_SCANCODE_MEDIA_PAUSE = 263;
    SDL_SCANCODE_MEDIA_RECORD = 264;
    SDL_SCANCODE_MEDIA_FAST_FORWARD = 265;
    SDL_SCANCODE_MEDIA_REWIND = 266;
    SDL_SCANCODE_MEDIA_NEXT_TRACK = 267;
    SDL_SCANCODE_MEDIA_PREVIOUS_TRACK = 268;
    SDL_SCANCODE_MEDIA_STOP = 269;
    SDL_SCANCODE_MEDIA_EJECT = 270;
    SDL_SCANCODE_MEDIA_PLAY_PAUSE = 271;
    SDL_SCANCODE_MEDIA_SELECT = 272;
    SDL_SCANCODE_AC_NEW = 273;
    SDL_SCANCODE_AC_OPEN = 274;
    SDL_SCANCODE_AC_CLOSE = 275;
    SDL_SCANCODE_AC_EXIT = 276;
    SDL_SCANCODE_AC_SAVE = 277;
    SDL_SCANCODE_AC_PRINT = 278;
    SDL_SCANCODE_AC_PROPERTIES = 279;
    SDL_SCANCODE_AC_SEARCH = 280;
    SDL_SCANCODE_AC_HOME = 281;
    SDL_SCANCODE_AC_BACK = 282;
    SDL_SCANCODE_AC_FORWARD = 283;
    SDL_SCANCODE_AC_STOP = 284;
    SDL_SCANCODE_AC_REFRESH = 285;
    SDL_SCANCODE_AC_BOOKMARKS = 286;
    SDL_SCANCODE_SOFTLEFT = 287;
    SDL_SCANCODE_SOFTRIGHT = 288;
    SDL_SCANCODE_CALL = 289;
    SDL_SCANCODE_ENDCALL = 290;
    SDL_SCANCODE_RESERVED = 400;
    SDL_SCANCODE_COUNT = 512;
};

pub const SDL_MouseID := Uint32;

@opaque
pub const SDL_Cursor := struct {};

pub const SDL_SystemCursor := enum open u32 {
    SDL_SYSTEM_CURSOR_DEFAULT = 0;
    SDL_SYSTEM_CURSOR_TEXT = 1;
    SDL_SYSTEM_CURSOR_WAIT = 2;
    SDL_SYSTEM_CURSOR_CROSSHAIR = 3;
    SDL_SYSTEM_CURSOR_PROGRESS = 4;
    SDL_SYSTEM_CURSOR_NWSE_RESIZE = 5;
    SDL_SYSTEM_CURSOR_NESW_RESIZE = 6;
    SDL_SYSTEM_CURSOR_EW_RESIZE = 7;
    SDL_SYSTEM_CURSOR_NS_RESIZE = 8;
    SDL_SYSTEM_CURSOR_MOVE = 9;
    SDL_SYSTEM_CURSOR_NOT_ALLOWED = 10;
    SDL_SYSTEM_CURSOR_POINTER = 11;
    SDL_SYSTEM_CURSOR_NW_RESIZE = 12;
    SDL_SYSTEM_CURSOR_N_RESIZE = 13;
    SDL_SYSTEM_CURSOR_NE_RESIZE = 14;
    SDL_SYSTEM_CURSOR_E_RESIZE = 15;
    SDL_SYSTEM_CURSOR_SE_RESIZE = 16;
    SDL_SYSTEM_CURSOR_S_RESIZE = 17;
    SDL_SYSTEM_CURSOR_SW_RESIZE = 18;
    SDL_SYSTEM_CURSOR_W_RESIZE = 19;
    SDL_SYSTEM_CURSOR_CONTEXT_MENU = 20;
    SDL_SYSTEM_CURSOR_HELP = 21;
    SDL_SYSTEM_CURSOR_CELL = 22;
    SDL_SYSTEM_CURSOR_VERTICAL_TEXT = 23;
    SDL_SYSTEM_CURSOR_ALIAS = 24;
    SDL_SYSTEM_CURSOR_COPY = 25;
    SDL_SYSTEM_CURSOR_NO_DROP = 26;
    SDL_SYSTEM_CURSOR_GRAB = 27;
    SDL_SYSTEM_CURSOR_GRABBING = 28;
    SDL_SYSTEM_CURSOR_COL_RESIZE = 29;
    SDL_SYSTEM_CURSOR_ROW_RESIZE = 30;
    SDL_SYSTEM_CURSOR_ALL_SCROLL = 31;
    SDL_SYSTEM_CURSOR_ZOOM_IN = 32;
    SDL_SYSTEM_CURSOR_ZOOM_OUT = 33;
    SDL_SYSTEM_CURSOR_COUNT = 34;
};

pub const SDL_MouseWheelDirection := enum open u32 {
    SDL_MOUSEWHEEL_NORMAL = 0;
    SDL_MOUSEWHEEL_FLIPPED = 1;
};

@c_layout
pub const SDL_CursorFrameInfo := struct {
    surface: ?*mut SDL_Surface = .none;
    duration: Uint32 = 0;
};

pub const SDL_MouseButtonFlags := Uint32;
pub const SDL_BUTTON_LEFT: c_int = 1;
pub const SDL_BUTTON_MIDDLE: c_int = 2;
pub const SDL_BUTTON_RIGHT: c_int = 3;
pub const SDL_BUTTON_X1: c_int = 4;
pub const SDL_BUTTON_X2: c_int = 5;
pub const SDL_BUTTON_LMASK: c_uint = 1;
pub const SDL_BUTTON_MMASK: c_uint = 2;
pub const SDL_BUTTON_RMASK: c_uint = 4;
pub const SDL_BUTTON_X1MASK: c_uint = 8;
pub const SDL_BUTTON_X2MASK: c_uint = 16;
pub const SDL_MouseMotionTransformCallback := ?c_fn(
    fn(
        argument_0: ?*mut u8,
        argument_1: Uint64,
        argument_2: ?*mut SDL_Window,
        argument_3: SDL_MouseID,
        argument_4: ?*mut c_float,
        argument_5: ?*mut c_float,
    ),
);

@c_import(.{ library = "sdl" })
pub const SDL_HasMouse: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetMice: fn(count: ?*mut c_int) -> ?*mut SDL_MouseID;

@c_import(.{ library = "sdl" })
pub const SDL_GetMouseNameForID: fn(instance_id: SDL_MouseID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetMouseFocus: fn() -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetMouseState: fn(x: ?*mut c_float, y: ?*mut c_float) -> SDL_MouseButtonFlags;

@c_import(.{ library = "sdl" })
pub const SDL_GetGlobalMouseState: fn(x: ?*mut c_float, y: ?*mut c_float) -> SDL_MouseButtonFlags;

@c_import(.{ library = "sdl" })
pub const SDL_GetRelativeMouseState: fn(x: ?*mut c_float, y: ?*mut c_float) -> SDL_MouseButtonFlags;

@c_import(.{ library = "sdl" })
pub const SDL_WarpMouseInWindow: fn(window: ?*mut SDL_Window, x: c_float, y: c_float);

@c_import(.{ library = "sdl" })
pub const SDL_WarpMouseGlobal: fn(x: c_float, y: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRelativeMouseTransform: fn(callback: SDL_MouseMotionTransformCallback, userdata: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetWindowRelativeMouseMode: fn(window: ?*mut SDL_Window, enabled: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetWindowRelativeMouseMode: fn(window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CaptureMouse: fn(enabled: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateCursor: fn(
    data: ?*u8,
    mask: ?*u8,
    w: c_int,
    h: c_int,
    hot_x: c_int,
    hot_y: c_int,
) -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_CreateColorCursor: fn(surface: ?*mut SDL_Surface, hot_x: c_int, hot_y: c_int) -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_CreateAnimatedCursor: fn(
    frames: ?*mut SDL_CursorFrameInfo,
    frame_count: c_int,
    hot_x: c_int,
    hot_y: c_int,
) -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_CreateSystemCursor: fn(id: SDL_SystemCursor) -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_SetCursor: fn(cursor: ?*mut SDL_Cursor) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCursor: fn() -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_GetDefaultCursor: fn() -> ?*mut SDL_Cursor;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyCursor: fn(cursor: ?*mut SDL_Cursor);

@c_import(.{ library = "sdl" })
pub const SDL_ShowCursor: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HideCursor: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CursorVisible: fn() -> b8;

pub const SDL_PROP_GLOBAL_NOTIFICATION_HEADER_ICON_STRING: *u8 = "SDL.notification.header_icon";
pub const SDL_NotificationID := Uint32;

pub const SDL_NotificationPriority := enum open s32 {
    SDL_NOTIFICATION_PRIORITY_LOW = -1;
    SDL_NOTIFICATION_PRIORITY_NORMAL = 0;
    SDL_NOTIFICATION_PRIORITY_HIGH = 1;
    SDL_NOTIFICATION_PRIORITY_CRITICAL = 2;
};

pub const SDL_NotificationActionType := enum open u32 {
    SDL_NOTIFICATION_ACTION_TYPE_BUTTON = 1;
};

@c_union
pub const SDL_NotificationAction := union {
    type: SDL_NotificationActionType;
    button: SDL_NotificationAction_button;
    padding: u8[128];
};

@c_layout
pub const SDL_NotificationAction_button := struct {
    type: SDL_NotificationActionType;
    action_id: ?*u8 = .none;
    action_label: ?*u8 = .none;
};

pub const SDL_PROP_NOTIFICATION_ACTIONS_POINTER: *u8 = "SDL.notification.actions";
pub const SDL_PROP_NOTIFICATION_ACTION_COUNT_NUMBER: *u8 = "SDL.notification.action_count";
pub const SDL_PROP_NOTIFICATION_IMAGE_POINTER: *u8 = "SDL.notification.image";
pub const SDL_PROP_NOTIFICATION_MESSAGE_STRING: *u8 = "SDL.notification.message";
pub const SDL_PROP_NOTIFICATION_PRIORITY_NUMBER: *u8 = "SDL.notification.priority";
pub const SDL_PROP_NOTIFICATION_REPLACES_NUMBER: *u8 = "SDL.notification.replaces";
pub const SDL_PROP_NOTIFICATION_SOUND_STRING: *u8 = "SDL.notification.sound";
pub const SDL_PROP_NOTIFICATION_TRANSIENT_BOOLEAN: *u8 = "SDL.notification.transient";
pub const SDL_PROP_NOTIFICATION_TITLE_STRING: *u8 = "SDL.notification.title";

@c_import(.{ library = "sdl" })
pub const SDL_RequestNotificationPermission: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ShowNotificationWithProperties: fn(props: SDL_PropertiesID) -> SDL_NotificationID;

@c_import(.{ library = "sdl" })
pub const SDL_ShowNotification: fn(
    title: ?*u8,
    message: ?*u8,
    image: ?*mut SDL_Surface,
    actions: ?*mut SDL_NotificationAction,
    num_actions: c_int,
) -> SDL_NotificationID;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveNotification: fn(notification: SDL_NotificationID) -> b8;

pub const SDL_PenID := Uint32;
pub const SDL_PEN_MOUSEID: SDL_MouseID = 4294967294;
pub const SDL_PEN_TOUCHID: SDL_TouchID = 18446744073709551614;
pub const SDL_PenInputFlags := Uint32;
pub const SDL_PEN_INPUT_DOWN: c_uint = 1;
pub const SDL_PEN_INPUT_BUTTON_1: c_uint = 2;
pub const SDL_PEN_INPUT_BUTTON_2: c_uint = 4;
pub const SDL_PEN_INPUT_BUTTON_3: c_uint = 8;
pub const SDL_PEN_INPUT_BUTTON_4: c_uint = 16;
pub const SDL_PEN_INPUT_BUTTON_5: c_uint = 32;
pub const SDL_PEN_INPUT_ERASER_TIP: c_uint = 1073741824;
pub const SDL_PEN_INPUT_IN_PROXIMITY: c_uint = 2147483648;

pub const SDL_PenAxis := enum open u32 {
    SDL_PEN_AXIS_PRESSURE = 0;
    SDL_PEN_AXIS_XTILT = 1;
    SDL_PEN_AXIS_YTILT = 2;
    SDL_PEN_AXIS_DISTANCE = 3;
    SDL_PEN_AXIS_ROTATION = 4;
    SDL_PEN_AXIS_SLIDER = 5;
    SDL_PEN_AXIS_TANGENTIAL_PRESSURE = 6;
    SDL_PEN_AXIS_COUNT = 7;
};

pub const SDL_PenDeviceType := enum open s32 {
    SDL_PEN_DEVICE_TYPE_INVALID = -1;
    SDL_PEN_DEVICE_TYPE_UNKNOWN = 0;
    SDL_PEN_DEVICE_TYPE_DIRECT = 1;
    SDL_PEN_DEVICE_TYPE_INDIRECT = 2;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetPenDeviceType: fn(instance_id: SDL_PenID) -> SDL_PenDeviceType;

pub const SDL_TouchID := Uint64;
pub const SDL_FingerID := Uint64;

pub const SDL_TouchDeviceType := enum open s32 {
    SDL_TOUCH_DEVICE_INVALID = -1;
    SDL_TOUCH_DEVICE_DIRECT = 0;
    SDL_TOUCH_DEVICE_INDIRECT_ABSOLUTE = 1;
    SDL_TOUCH_DEVICE_INDIRECT_RELATIVE = 2;
};

@c_layout
pub const SDL_Finger := struct {
    id: SDL_FingerID = 0;
    x: c_float = 0.0;
    y: c_float = 0.0;
    pressure: c_float = 0.0;
};

pub const SDL_TOUCH_MOUSEID: SDL_MouseID = 4294967295;
pub const SDL_MOUSE_TOUCHID: SDL_TouchID = 18446744073709551615;

@c_import(.{ library = "sdl" })
pub const SDL_GetTouchDevices: fn(count: ?*mut c_int) -> ?*mut SDL_TouchID;

@c_import(.{ library = "sdl" })
pub const SDL_GetTouchDeviceName: fn(touchID: SDL_TouchID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTouchDeviceType: fn(touchID: SDL_TouchID) -> SDL_TouchDeviceType;

@c_import(.{ library = "sdl" })
pub const SDL_GetTouchFingers: fn(touchID: SDL_TouchID, count: ?*mut c_int) -> ?*mut ?*mut SDL_Finger;

@c_import(.{ library = "sdl" })
pub const SDL_GetBasePath: fn() -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPrefPath: fn(org: ?*u8, app: ?*u8) -> ?*mut u8;

pub const SDL_Folder := enum open u32 {
    SDL_FOLDER_HOME = 0;
    SDL_FOLDER_DESKTOP = 1;
    SDL_FOLDER_DOCUMENTS = 2;
    SDL_FOLDER_DOWNLOADS = 3;
    SDL_FOLDER_MUSIC = 4;
    SDL_FOLDER_PICTURES = 5;
    SDL_FOLDER_PUBLICSHARE = 6;
    SDL_FOLDER_SAVEDGAMES = 7;
    SDL_FOLDER_SCREENSHOTS = 8;
    SDL_FOLDER_TEMPLATES = 9;
    SDL_FOLDER_VIDEOS = 10;
    SDL_FOLDER_COUNT = 11;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetUserFolder: fn(folder: SDL_Folder) -> ?*u8;

pub const SDL_PathType := enum open u32 {
    SDL_PATHTYPE_NONE = 0;
    SDL_PATHTYPE_FILE = 1;
    SDL_PATHTYPE_DIRECTORY = 2;
    SDL_PATHTYPE_OTHER = 3;
};

@c_layout
pub const SDL_PathInfo := struct {
    type: SDL_PathType = .SDL_PATHTYPE_NONE;
    size: Uint64 = 0;
    create_time: SDL_Time = 0;
    modify_time: SDL_Time = 0;
    access_time: SDL_Time = 0;
};

pub const SDL_GlobFlags := Uint32;
pub const SDL_GLOB_CASEINSENSITIVE: c_uint = 1;

@c_import(.{ library = "sdl" })
pub const SDL_CreateDirectory: fn(path: ?*u8) -> b8;

pub const SDL_EnumerationResult := enum open u32 {
    SDL_ENUM_CONTINUE = 0;
    SDL_ENUM_SUCCESS = 1;
    SDL_ENUM_FAILURE = 2;
};

pub const SDL_EnumerateDirectoryCallback := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8) -> SDL_EnumerationResult,
);

@c_import(.{ library = "sdl" })
pub const SDL_EnumerateDirectory: fn(path: ?*u8, callback: SDL_EnumerateDirectoryCallback, userdata: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RemovePath: fn(path: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenamePath: fn(oldpath: ?*u8, newpath: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CopyFile: fn(oldpath: ?*u8, newpath: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPathInfo: fn(path: ?*u8, info: ?*mut SDL_PathInfo) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GlobDirectory: fn(path: ?*u8, pattern: ?*u8, flags: SDL_GlobFlags, count: ?*mut c_int) -> ?*mut ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentDirectory: fn() -> ?*mut u8;

@opaque
pub const SDL_GPUDevice := struct {};

@opaque
pub const SDL_GPUBuffer := struct {};

@opaque
pub const SDL_GPUTransferBuffer := struct {};

@opaque
pub const SDL_GPUTexture := struct {};

@opaque
pub const SDL_GPUSampler := struct {};

@opaque
pub const SDL_GPUShader := struct {};

@opaque
pub const SDL_GPUComputePipeline := struct {};

@opaque
pub const SDL_GPUGraphicsPipeline := struct {};

@opaque
pub const SDL_GPUCommandBuffer := struct {};

@opaque
pub const SDL_GPURenderPass := struct {};

@opaque
pub const SDL_GPUComputePass := struct {};

@opaque
pub const SDL_GPUCopyPass := struct {};

@opaque
pub const SDL_GPUFence := struct {};

pub const SDL_GPUPrimitiveType := enum open u32 {
    SDL_GPU_PRIMITIVETYPE_TRIANGLELIST = 0;
    SDL_GPU_PRIMITIVETYPE_TRIANGLESTRIP = 1;
    SDL_GPU_PRIMITIVETYPE_LINELIST = 2;
    SDL_GPU_PRIMITIVETYPE_LINESTRIP = 3;
    SDL_GPU_PRIMITIVETYPE_POINTLIST = 4;
};

pub const SDL_GPULoadOp := enum open u32 {
    SDL_GPU_LOADOP_LOAD = 0;
    SDL_GPU_LOADOP_CLEAR = 1;
    SDL_GPU_LOADOP_DONT_CARE = 2;
};

pub const SDL_GPUStoreOp := enum open u32 {
    SDL_GPU_STOREOP_STORE = 0;
    SDL_GPU_STOREOP_DONT_CARE = 1;
    SDL_GPU_STOREOP_RESOLVE = 2;
    SDL_GPU_STOREOP_RESOLVE_AND_STORE = 3;
};

pub const SDL_GPUIndexElementSize := enum open u32 {
    SDL_GPU_INDEXELEMENTSIZE_16BIT = 0;
    SDL_GPU_INDEXELEMENTSIZE_32BIT = 1;
};

pub const SDL_GPUTextureFormat := enum open u32 {
    SDL_GPU_TEXTUREFORMAT_INVALID = 0;
    SDL_GPU_TEXTUREFORMAT_A8_UNORM = 1;
    SDL_GPU_TEXTUREFORMAT_R8_UNORM = 2;
    SDL_GPU_TEXTUREFORMAT_R8G8_UNORM = 3;
    SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM = 4;
    SDL_GPU_TEXTUREFORMAT_R16_UNORM = 5;
    SDL_GPU_TEXTUREFORMAT_R16G16_UNORM = 6;
    SDL_GPU_TEXTUREFORMAT_R16G16B16A16_UNORM = 7;
    SDL_GPU_TEXTUREFORMAT_R10G10B10A2_UNORM = 8;
    SDL_GPU_TEXTUREFORMAT_B5G6R5_UNORM = 9;
    SDL_GPU_TEXTUREFORMAT_B5G5R5A1_UNORM = 10;
    SDL_GPU_TEXTUREFORMAT_B4G4R4A4_UNORM = 11;
    SDL_GPU_TEXTUREFORMAT_B8G8R8A8_UNORM = 12;
    SDL_GPU_TEXTUREFORMAT_BC1_RGBA_UNORM = 13;
    SDL_GPU_TEXTUREFORMAT_BC2_RGBA_UNORM = 14;
    SDL_GPU_TEXTUREFORMAT_BC3_RGBA_UNORM = 15;
    SDL_GPU_TEXTUREFORMAT_BC4_R_UNORM = 16;
    SDL_GPU_TEXTUREFORMAT_BC5_RG_UNORM = 17;
    SDL_GPU_TEXTUREFORMAT_BC7_RGBA_UNORM = 18;
    SDL_GPU_TEXTUREFORMAT_BC6H_RGB_FLOAT = 19;
    SDL_GPU_TEXTUREFORMAT_BC6H_RGB_UFLOAT = 20;
    SDL_GPU_TEXTUREFORMAT_R8_SNORM = 21;
    SDL_GPU_TEXTUREFORMAT_R8G8_SNORM = 22;
    SDL_GPU_TEXTUREFORMAT_R8G8B8A8_SNORM = 23;
    SDL_GPU_TEXTUREFORMAT_R16_SNORM = 24;
    SDL_GPU_TEXTUREFORMAT_R16G16_SNORM = 25;
    SDL_GPU_TEXTUREFORMAT_R16G16B16A16_SNORM = 26;
    SDL_GPU_TEXTUREFORMAT_R16_FLOAT = 27;
    SDL_GPU_TEXTUREFORMAT_R16G16_FLOAT = 28;
    SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT = 29;
    SDL_GPU_TEXTUREFORMAT_R32_FLOAT = 30;
    SDL_GPU_TEXTUREFORMAT_R32G32_FLOAT = 31;
    SDL_GPU_TEXTUREFORMAT_R32G32B32A32_FLOAT = 32;
    SDL_GPU_TEXTUREFORMAT_R11G11B10_UFLOAT = 33;
    SDL_GPU_TEXTUREFORMAT_R8_UINT = 34;
    SDL_GPU_TEXTUREFORMAT_R8G8_UINT = 35;
    SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UINT = 36;
    SDL_GPU_TEXTUREFORMAT_R16_UINT = 37;
    SDL_GPU_TEXTUREFORMAT_R16G16_UINT = 38;
    SDL_GPU_TEXTUREFORMAT_R16G16B16A16_UINT = 39;
    SDL_GPU_TEXTUREFORMAT_R32_UINT = 40;
    SDL_GPU_TEXTUREFORMAT_R32G32_UINT = 41;
    SDL_GPU_TEXTUREFORMAT_R32G32B32A32_UINT = 42;
    SDL_GPU_TEXTUREFORMAT_R8_INT = 43;
    SDL_GPU_TEXTUREFORMAT_R8G8_INT = 44;
    SDL_GPU_TEXTUREFORMAT_R8G8B8A8_INT = 45;
    SDL_GPU_TEXTUREFORMAT_R16_INT = 46;
    SDL_GPU_TEXTUREFORMAT_R16G16_INT = 47;
    SDL_GPU_TEXTUREFORMAT_R16G16B16A16_INT = 48;
    SDL_GPU_TEXTUREFORMAT_R32_INT = 49;
    SDL_GPU_TEXTUREFORMAT_R32G32_INT = 50;
    SDL_GPU_TEXTUREFORMAT_R32G32B32A32_INT = 51;
    SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM_SRGB = 52;
    SDL_GPU_TEXTUREFORMAT_B8G8R8A8_UNORM_SRGB = 53;
    SDL_GPU_TEXTUREFORMAT_BC1_RGBA_UNORM_SRGB = 54;
    SDL_GPU_TEXTUREFORMAT_BC2_RGBA_UNORM_SRGB = 55;
    SDL_GPU_TEXTUREFORMAT_BC3_RGBA_UNORM_SRGB = 56;
    SDL_GPU_TEXTUREFORMAT_BC7_RGBA_UNORM_SRGB = 57;
    SDL_GPU_TEXTUREFORMAT_D16_UNORM = 58;
    SDL_GPU_TEXTUREFORMAT_D24_UNORM = 59;
    SDL_GPU_TEXTUREFORMAT_D32_FLOAT = 60;
    SDL_GPU_TEXTUREFORMAT_D24_UNORM_S8_UINT = 61;
    SDL_GPU_TEXTUREFORMAT_D32_FLOAT_S8_UINT = 62;
    SDL_GPU_TEXTUREFORMAT_ASTC_4x4_UNORM = 63;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x4_UNORM = 64;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x5_UNORM = 65;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x5_UNORM = 66;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x6_UNORM = 67;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x5_UNORM = 68;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x6_UNORM = 69;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x8_UNORM = 70;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x5_UNORM = 71;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x6_UNORM = 72;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x8_UNORM = 73;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x10_UNORM = 74;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x10_UNORM = 75;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x12_UNORM = 76;
    SDL_GPU_TEXTUREFORMAT_ASTC_4x4_UNORM_SRGB = 77;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x4_UNORM_SRGB = 78;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x5_UNORM_SRGB = 79;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x5_UNORM_SRGB = 80;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x6_UNORM_SRGB = 81;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x5_UNORM_SRGB = 82;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x6_UNORM_SRGB = 83;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x8_UNORM_SRGB = 84;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x5_UNORM_SRGB = 85;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x6_UNORM_SRGB = 86;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x8_UNORM_SRGB = 87;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x10_UNORM_SRGB = 88;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x10_UNORM_SRGB = 89;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x12_UNORM_SRGB = 90;
    SDL_GPU_TEXTUREFORMAT_ASTC_4x4_FLOAT = 91;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x4_FLOAT = 92;
    SDL_GPU_TEXTUREFORMAT_ASTC_5x5_FLOAT = 93;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x5_FLOAT = 94;
    SDL_GPU_TEXTUREFORMAT_ASTC_6x6_FLOAT = 95;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x5_FLOAT = 96;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x6_FLOAT = 97;
    SDL_GPU_TEXTUREFORMAT_ASTC_8x8_FLOAT = 98;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x5_FLOAT = 99;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x6_FLOAT = 100;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x8_FLOAT = 101;
    SDL_GPU_TEXTUREFORMAT_ASTC_10x10_FLOAT = 102;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x10_FLOAT = 103;
    SDL_GPU_TEXTUREFORMAT_ASTC_12x12_FLOAT = 104;
};

pub const SDL_GPUTextureUsageFlags := Uint32;
pub const SDL_GPU_TEXTUREUSAGE_SAMPLER: c_uint = 1;
pub const SDL_GPU_TEXTUREUSAGE_COLOR_TARGET: c_uint = 2;
pub const SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET: c_uint = 4;
pub const SDL_GPU_TEXTUREUSAGE_GRAPHICS_STORAGE_READ: c_uint = 8;
pub const SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_READ: c_uint = 16;
pub const SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_WRITE: c_uint = 32;
pub const SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE: c_uint = 64;

pub const SDL_GPUTextureType := enum open u32 {
    SDL_GPU_TEXTURETYPE_2D = 0;
    SDL_GPU_TEXTURETYPE_2D_ARRAY = 1;
    SDL_GPU_TEXTURETYPE_3D = 2;
    SDL_GPU_TEXTURETYPE_CUBE = 3;
    SDL_GPU_TEXTURETYPE_CUBE_ARRAY = 4;
};

pub const SDL_GPUSampleCount := enum open u32 {
    SDL_GPU_SAMPLECOUNT_1 = 0;
    SDL_GPU_SAMPLECOUNT_2 = 1;
    SDL_GPU_SAMPLECOUNT_4 = 2;
    SDL_GPU_SAMPLECOUNT_8 = 3;
};

pub const SDL_GPUCubeMapFace := enum open u32 {
    SDL_GPU_CUBEMAPFACE_POSITIVEX = 0;
    SDL_GPU_CUBEMAPFACE_NEGATIVEX = 1;
    SDL_GPU_CUBEMAPFACE_POSITIVEY = 2;
    SDL_GPU_CUBEMAPFACE_NEGATIVEY = 3;
    SDL_GPU_CUBEMAPFACE_POSITIVEZ = 4;
    SDL_GPU_CUBEMAPFACE_NEGATIVEZ = 5;
};

pub const SDL_GPUBufferUsageFlags := Uint32;
pub const SDL_GPU_BUFFERUSAGE_VERTEX: c_uint = 1;
pub const SDL_GPU_BUFFERUSAGE_INDEX: c_uint = 2;
pub const SDL_GPU_BUFFERUSAGE_INDIRECT: c_uint = 4;
pub const SDL_GPU_BUFFERUSAGE_GRAPHICS_STORAGE_READ: c_uint = 8;
pub const SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_READ: c_uint = 16;
pub const SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_WRITE: c_uint = 32;

pub const SDL_GPUTransferBufferUsage := enum open u32 {
    SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD = 0;
    SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD = 1;
};

pub const SDL_GPUShaderStage := enum open u32 {
    SDL_GPU_SHADERSTAGE_VERTEX = 0;
    SDL_GPU_SHADERSTAGE_FRAGMENT = 1;
};

pub const SDL_GPUShaderFormat := Uint32;
pub const SDL_GPU_SHADERFORMAT_INVALID: c_int = 0;
pub const SDL_GPU_SHADERFORMAT_PRIVATE: c_uint = 1;
pub const SDL_GPU_SHADERFORMAT_SPIRV: c_uint = 2;
pub const SDL_GPU_SHADERFORMAT_DXBC: c_uint = 4;
pub const SDL_GPU_SHADERFORMAT_DXIL: c_uint = 8;
pub const SDL_GPU_SHADERFORMAT_MSL: c_uint = 16;
pub const SDL_GPU_SHADERFORMAT_METALLIB: c_uint = 32;

pub const SDL_GPUVertexElementFormat := enum open u32 {
    SDL_GPU_VERTEXELEMENTFORMAT_INVALID = 0;
    SDL_GPU_VERTEXELEMENTFORMAT_INT = 1;
    SDL_GPU_VERTEXELEMENTFORMAT_INT2 = 2;
    SDL_GPU_VERTEXELEMENTFORMAT_INT3 = 3;
    SDL_GPU_VERTEXELEMENTFORMAT_INT4 = 4;
    SDL_GPU_VERTEXELEMENTFORMAT_UINT = 5;
    SDL_GPU_VERTEXELEMENTFORMAT_UINT2 = 6;
    SDL_GPU_VERTEXELEMENTFORMAT_UINT3 = 7;
    SDL_GPU_VERTEXELEMENTFORMAT_UINT4 = 8;
    SDL_GPU_VERTEXELEMENTFORMAT_FLOAT = 9;
    SDL_GPU_VERTEXELEMENTFORMAT_FLOAT2 = 10;
    SDL_GPU_VERTEXELEMENTFORMAT_FLOAT3 = 11;
    SDL_GPU_VERTEXELEMENTFORMAT_FLOAT4 = 12;
    SDL_GPU_VERTEXELEMENTFORMAT_BYTE2 = 13;
    SDL_GPU_VERTEXELEMENTFORMAT_BYTE4 = 14;
    SDL_GPU_VERTEXELEMENTFORMAT_UBYTE2 = 15;
    SDL_GPU_VERTEXELEMENTFORMAT_UBYTE4 = 16;
    SDL_GPU_VERTEXELEMENTFORMAT_BYTE2_NORM = 17;
    SDL_GPU_VERTEXELEMENTFORMAT_BYTE4_NORM = 18;
    SDL_GPU_VERTEXELEMENTFORMAT_UBYTE2_NORM = 19;
    SDL_GPU_VERTEXELEMENTFORMAT_UBYTE4_NORM = 20;
    SDL_GPU_VERTEXELEMENTFORMAT_SHORT2 = 21;
    SDL_GPU_VERTEXELEMENTFORMAT_SHORT4 = 22;
    SDL_GPU_VERTEXELEMENTFORMAT_USHORT2 = 23;
    SDL_GPU_VERTEXELEMENTFORMAT_USHORT4 = 24;
    SDL_GPU_VERTEXELEMENTFORMAT_SHORT2_NORM = 25;
    SDL_GPU_VERTEXELEMENTFORMAT_SHORT4_NORM = 26;
    SDL_GPU_VERTEXELEMENTFORMAT_USHORT2_NORM = 27;
    SDL_GPU_VERTEXELEMENTFORMAT_USHORT4_NORM = 28;
    SDL_GPU_VERTEXELEMENTFORMAT_HALF2 = 29;
    SDL_GPU_VERTEXELEMENTFORMAT_HALF4 = 30;
};

pub const SDL_GPUVertexInputRate := enum open u32 {
    SDL_GPU_VERTEXINPUTRATE_VERTEX = 0;
    SDL_GPU_VERTEXINPUTRATE_INSTANCE = 1;
};

pub const SDL_GPUFillMode := enum open u32 {
    SDL_GPU_FILLMODE_FILL = 0;
    SDL_GPU_FILLMODE_LINE = 1;
};

pub const SDL_GPUCullMode := enum open u32 {
    SDL_GPU_CULLMODE_NONE = 0;
    SDL_GPU_CULLMODE_FRONT = 1;
    SDL_GPU_CULLMODE_BACK = 2;
};

pub const SDL_GPUFrontFace := enum open u32 {
    SDL_GPU_FRONTFACE_COUNTER_CLOCKWISE = 0;
    SDL_GPU_FRONTFACE_CLOCKWISE = 1;
};

pub const SDL_GPUCompareOp := enum open u32 {
    SDL_GPU_COMPAREOP_INVALID = 0;
    SDL_GPU_COMPAREOP_NEVER = 1;
    SDL_GPU_COMPAREOP_LESS = 2;
    SDL_GPU_COMPAREOP_EQUAL = 3;
    SDL_GPU_COMPAREOP_LESS_OR_EQUAL = 4;
    SDL_GPU_COMPAREOP_GREATER = 5;
    SDL_GPU_COMPAREOP_NOT_EQUAL = 6;
    SDL_GPU_COMPAREOP_GREATER_OR_EQUAL = 7;
    SDL_GPU_COMPAREOP_ALWAYS = 8;
};

pub const SDL_GPUStencilOp := enum open u32 {
    SDL_GPU_STENCILOP_INVALID = 0;
    SDL_GPU_STENCILOP_KEEP = 1;
    SDL_GPU_STENCILOP_ZERO = 2;
    SDL_GPU_STENCILOP_REPLACE = 3;
    SDL_GPU_STENCILOP_INCREMENT_AND_CLAMP = 4;
    SDL_GPU_STENCILOP_DECREMENT_AND_CLAMP = 5;
    SDL_GPU_STENCILOP_INVERT = 6;
    SDL_GPU_STENCILOP_INCREMENT_AND_WRAP = 7;
    SDL_GPU_STENCILOP_DECREMENT_AND_WRAP = 8;
};

pub const SDL_GPUBlendOp := enum open u32 {
    SDL_GPU_BLENDOP_INVALID = 0;
    SDL_GPU_BLENDOP_ADD = 1;
    SDL_GPU_BLENDOP_SUBTRACT = 2;
    SDL_GPU_BLENDOP_REVERSE_SUBTRACT = 3;
    SDL_GPU_BLENDOP_MIN = 4;
    SDL_GPU_BLENDOP_MAX = 5;
};

pub const SDL_GPUBlendFactor := enum open u32 {
    SDL_GPU_BLENDFACTOR_INVALID = 0;
    SDL_GPU_BLENDFACTOR_ZERO = 1;
    SDL_GPU_BLENDFACTOR_ONE = 2;
    SDL_GPU_BLENDFACTOR_SRC_COLOR = 3;
    SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_COLOR = 4;
    SDL_GPU_BLENDFACTOR_DST_COLOR = 5;
    SDL_GPU_BLENDFACTOR_ONE_MINUS_DST_COLOR = 6;
    SDL_GPU_BLENDFACTOR_SRC_ALPHA = 7;
    SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_ALPHA = 8;
    SDL_GPU_BLENDFACTOR_DST_ALPHA = 9;
    SDL_GPU_BLENDFACTOR_ONE_MINUS_DST_ALPHA = 10;
    SDL_GPU_BLENDFACTOR_CONSTANT_COLOR = 11;
    SDL_GPU_BLENDFACTOR_ONE_MINUS_CONSTANT_COLOR = 12;
    SDL_GPU_BLENDFACTOR_SRC_ALPHA_SATURATE = 13;
};

pub const SDL_GPUColorComponentFlags := Uint8;
pub const SDL_GPU_COLORCOMPONENT_R: c_uint = 1;
pub const SDL_GPU_COLORCOMPONENT_G: c_uint = 2;
pub const SDL_GPU_COLORCOMPONENT_B: c_uint = 4;
pub const SDL_GPU_COLORCOMPONENT_A: c_uint = 8;

pub const SDL_GPUFilter := enum open u32 {
    SDL_GPU_FILTER_NEAREST = 0;
    SDL_GPU_FILTER_LINEAR = 1;
};

pub const SDL_GPUSamplerMipmapMode := enum open u32 {
    SDL_GPU_SAMPLERMIPMAPMODE_NEAREST = 0;
    SDL_GPU_SAMPLERMIPMAPMODE_LINEAR = 1;
};

pub const SDL_GPUSamplerAddressMode := enum open u32 {
    SDL_GPU_SAMPLERADDRESSMODE_REPEAT = 0;
    SDL_GPU_SAMPLERADDRESSMODE_MIRRORED_REPEAT = 1;
    SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE = 2;
};

pub const SDL_GPUPresentMode := enum open u32 {
    SDL_GPU_PRESENTMODE_VSYNC = 0;
    SDL_GPU_PRESENTMODE_IMMEDIATE = 1;
    SDL_GPU_PRESENTMODE_MAILBOX = 2;
};

pub const SDL_GPUSwapchainComposition := enum open u32 {
    SDL_GPU_SWAPCHAINCOMPOSITION_SDR = 0;
    SDL_GPU_SWAPCHAINCOMPOSITION_SDR_LINEAR = 1;
    SDL_GPU_SWAPCHAINCOMPOSITION_HDR_EXTENDED_LINEAR = 2;
    SDL_GPU_SWAPCHAINCOMPOSITION_HDR10_ST2084 = 3;
};

@c_layout
pub const SDL_GPUViewport := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
    w: c_float = 0.0;
    h: c_float = 0.0;
    min_depth: c_float = 0.0;
    max_depth: c_float = 0.0;
};

@c_layout
pub const SDL_GPUTextureTransferInfo := struct {
    transfer_buffer: ?*mut SDL_GPUTransferBuffer = .none;
    offset: Uint32 = 0;
    pixels_per_row: Uint32 = 0;
    rows_per_layer: Uint32 = 0;
};

@c_layout
pub const SDL_GPUTransferBufferLocation := struct {
    transfer_buffer: ?*mut SDL_GPUTransferBuffer = .none;
    offset: Uint32 = 0;
};

@c_layout
pub const SDL_GPUTextureLocation := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: Uint32 = 0;
    layer: Uint32 = 0;
    x: Uint32 = 0;
    y: Uint32 = 0;
    z: Uint32 = 0;
};

@c_layout
pub const SDL_GPUTextureRegion := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: Uint32 = 0;
    layer: Uint32 = 0;
    x: Uint32 = 0;
    y: Uint32 = 0;
    z: Uint32 = 0;
    w: Uint32 = 0;
    h: Uint32 = 0;
    d: Uint32 = 0;
};

@c_layout
pub const SDL_GPUBlitRegion := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: Uint32 = 0;
    layer_or_depth_plane: Uint32 = 0;
    x: Uint32 = 0;
    y: Uint32 = 0;
    w: Uint32 = 0;
    h: Uint32 = 0;
};

@c_layout
pub const SDL_GPUBufferLocation := struct {
    buffer: ?*mut SDL_GPUBuffer = .none;
    offset: Uint32 = 0;
};

@c_layout
pub const SDL_GPUBufferRegion := struct {
    buffer: ?*mut SDL_GPUBuffer = .none;
    offset: Uint32 = 0;
    size: Uint32 = 0;
};

@c_layout
pub const SDL_GPUIndirectDrawCommand := struct {
    num_vertices: Uint32 = 0;
    num_instances: Uint32 = 0;
    first_vertex: Uint32 = 0;
    first_instance: Uint32 = 0;
};

@c_layout
pub const SDL_GPUIndexedIndirectDrawCommand := struct {
    num_indices: Uint32 = 0;
    num_instances: Uint32 = 0;
    first_index: Uint32 = 0;
    vertex_offset: Sint32 = 0;
    first_instance: Uint32 = 0;
};

@c_layout
pub const SDL_GPUIndirectDispatchCommand := struct {
    groupcount_x: Uint32 = 0;
    groupcount_y: Uint32 = 0;
    groupcount_z: Uint32 = 0;
};

@c_layout
pub const SDL_GPUSamplerCreateInfo := struct {
    min_filter: SDL_GPUFilter = .SDL_GPU_FILTER_NEAREST;
    mag_filter: SDL_GPUFilter = .SDL_GPU_FILTER_NEAREST;
    mipmap_mode: SDL_GPUSamplerMipmapMode = .SDL_GPU_SAMPLERMIPMAPMODE_NEAREST;
    address_mode_u: SDL_GPUSamplerAddressMode = .SDL_GPU_SAMPLERADDRESSMODE_REPEAT;
    address_mode_v: SDL_GPUSamplerAddressMode = .SDL_GPU_SAMPLERADDRESSMODE_REPEAT;
    address_mode_w: SDL_GPUSamplerAddressMode = .SDL_GPU_SAMPLERADDRESSMODE_REPEAT;
    mip_lod_bias: c_float = 0.0;
    max_anisotropy: c_float = 0.0;
    compare_op: SDL_GPUCompareOp = .SDL_GPU_COMPAREOP_INVALID;
    min_lod: c_float = 0.0;
    max_lod: c_float = 0.0;
    enable_anisotropy: b8 = false;
    enable_compare: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUVertexBufferDescription := struct {
    slot: Uint32 = 0;
    pitch: Uint32 = 0;
    input_rate: SDL_GPUVertexInputRate = .SDL_GPU_VERTEXINPUTRATE_VERTEX;
    instance_step_rate: Uint32 = 0;
};

@c_layout
pub const SDL_GPUVertexAttribute := struct {
    location: Uint32 = 0;
    buffer_slot: Uint32 = 0;
    format: SDL_GPUVertexElementFormat = .SDL_GPU_VERTEXELEMENTFORMAT_INVALID;
    offset: Uint32 = 0;
};

@c_layout
pub const SDL_GPUVertexInputState := struct {
    vertex_buffer_descriptions: ?*SDL_GPUVertexBufferDescription = .none;
    num_vertex_buffers: Uint32 = 0;
    vertex_attributes: ?*SDL_GPUVertexAttribute = .none;
    num_vertex_attributes: Uint32 = 0;
};

@c_layout
pub const SDL_GPUStencilOpState := struct {
    fail_op: SDL_GPUStencilOp = .SDL_GPU_STENCILOP_INVALID;
    pass_op: SDL_GPUStencilOp = .SDL_GPU_STENCILOP_INVALID;
    depth_fail_op: SDL_GPUStencilOp = .SDL_GPU_STENCILOP_INVALID;
    compare_op: SDL_GPUCompareOp = .SDL_GPU_COMPAREOP_INVALID;
};

@c_layout
pub const SDL_GPUColorTargetBlendState := struct {
    src_color_blendfactor: SDL_GPUBlendFactor = .SDL_GPU_BLENDFACTOR_INVALID;
    dst_color_blendfactor: SDL_GPUBlendFactor = .SDL_GPU_BLENDFACTOR_INVALID;
    color_blend_op: SDL_GPUBlendOp = .SDL_GPU_BLENDOP_INVALID;
    src_alpha_blendfactor: SDL_GPUBlendFactor = .SDL_GPU_BLENDFACTOR_INVALID;
    dst_alpha_blendfactor: SDL_GPUBlendFactor = .SDL_GPU_BLENDFACTOR_INVALID;
    alpha_blend_op: SDL_GPUBlendOp = .SDL_GPU_BLENDOP_INVALID;
    color_write_mask: SDL_GPUColorComponentFlags = 0;
    enable_blend: b8 = false;
    enable_color_write_mask: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_GPUShaderCreateInfo := struct {
    code_size: u64 = 0;
    code: ?*u8 = .none;
    entrypoint: ?*u8 = .none;
    format: SDL_GPUShaderFormat = 0;
    stage: SDL_GPUShaderStage = .SDL_GPU_SHADERSTAGE_VERTEX;
    num_samplers: Uint32 = 0;
    num_storage_textures: Uint32 = 0;
    num_storage_buffers: Uint32 = 0;
    num_uniform_buffers: Uint32 = 0;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUTextureCreateInfo := struct {
    type: SDL_GPUTextureType = .SDL_GPU_TEXTURETYPE_2D;
    format: SDL_GPUTextureFormat = .SDL_GPU_TEXTUREFORMAT_INVALID;
    usage: SDL_GPUTextureUsageFlags = 0;
    width: Uint32 = 0;
    height: Uint32 = 0;
    layer_count_or_depth: Uint32 = 0;
    num_levels: Uint32 = 0;
    sample_count: SDL_GPUSampleCount = .SDL_GPU_SAMPLECOUNT_1;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUBufferCreateInfo := struct {
    usage: SDL_GPUBufferUsageFlags = 0;
    size: Uint32 = 0;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUTransferBufferCreateInfo := struct {
    usage: SDL_GPUTransferBufferUsage = .SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD;
    size: Uint32 = 0;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPURasterizerState := struct {
    fill_mode: SDL_GPUFillMode = .SDL_GPU_FILLMODE_FILL;
    cull_mode: SDL_GPUCullMode = .SDL_GPU_CULLMODE_NONE;
    front_face: SDL_GPUFrontFace = .SDL_GPU_FRONTFACE_COUNTER_CLOCKWISE;
    depth_bias_constant_factor: c_float = 0.0;
    depth_bias_clamp: c_float = 0.0;
    depth_bias_slope_factor: c_float = 0.0;
    enable_depth_bias: b8 = false;
    enable_depth_clip: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_GPUMultisampleState := struct {
    sample_count: SDL_GPUSampleCount = .SDL_GPU_SAMPLECOUNT_1;
    sample_mask: Uint32 = 0;
    enable_mask: b8 = false;
    enable_alpha_to_coverage: b8 = false;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_GPUDepthStencilState := struct {
    compare_op: SDL_GPUCompareOp = .SDL_GPU_COMPAREOP_INVALID;
    back_stencil_state: SDL_GPUStencilOpState = .{};
    front_stencil_state: SDL_GPUStencilOpState = .{};
    compare_mask: Uint8 = 0;
    write_mask: Uint8 = 0;
    enable_depth_test: b8 = false;
    enable_depth_write: b8 = false;
    enable_stencil_test: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_GPUColorTargetDescription := struct {
    format: SDL_GPUTextureFormat = .SDL_GPU_TEXTUREFORMAT_INVALID;
    blend_state: SDL_GPUColorTargetBlendState = .{};
};

@c_layout
pub const SDL_GPUGraphicsPipelineTargetInfo := struct {
    color_target_descriptions: ?*SDL_GPUColorTargetDescription = .none;
    num_color_targets: Uint32 = 0;
    depth_stencil_format: SDL_GPUTextureFormat = .SDL_GPU_TEXTUREFORMAT_INVALID;
    has_depth_stencil_target: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_GPUGraphicsPipelineCreateInfo := struct {
    vertex_shader: ?*mut SDL_GPUShader = .none;
    fragment_shader: ?*mut SDL_GPUShader = .none;
    vertex_input_state: SDL_GPUVertexInputState = .{};
    primitive_type: SDL_GPUPrimitiveType = .SDL_GPU_PRIMITIVETYPE_TRIANGLELIST;
    rasterizer_state: SDL_GPURasterizerState = .{};
    multisample_state: SDL_GPUMultisampleState = .{};
    depth_stencil_state: SDL_GPUDepthStencilState = .{};
    target_info: SDL_GPUGraphicsPipelineTargetInfo = .{};
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUComputePipelineCreateInfo := struct {
    code_size: u64 = 0;
    code: ?*u8 = .none;
    entrypoint: ?*u8 = .none;
    format: SDL_GPUShaderFormat = 0;
    num_samplers: Uint32 = 0;
    num_readonly_storage_textures: Uint32 = 0;
    num_readonly_storage_buffers: Uint32 = 0;
    num_readwrite_storage_textures: Uint32 = 0;
    num_readwrite_storage_buffers: Uint32 = 0;
    num_uniform_buffers: Uint32 = 0;
    threadcount_x: Uint32 = 0;
    threadcount_y: Uint32 = 0;
    threadcount_z: Uint32 = 0;
    props: SDL_PropertiesID = 0;
};

@c_layout
pub const SDL_GPUColorTargetInfo := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: Uint32 = 0;
    layer_or_depth_plane: Uint32 = 0;
    clear_color: SDL_FColor = .{};
    load_op: SDL_GPULoadOp = .SDL_GPU_LOADOP_LOAD;
    store_op: SDL_GPUStoreOp = .SDL_GPU_STOREOP_STORE;
    resolve_texture: ?*mut SDL_GPUTexture = .none;
    resolve_mip_level: Uint32 = 0;
    resolve_layer: Uint32 = 0;
    cycle: b8 = false;
    cycle_resolve_texture: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
};

@c_layout
pub const SDL_GPUDepthStencilTargetInfo := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    clear_depth: c_float = 0.0;
    load_op: SDL_GPULoadOp = .SDL_GPU_LOADOP_LOAD;
    store_op: SDL_GPUStoreOp = .SDL_GPU_STOREOP_STORE;
    stencil_load_op: SDL_GPULoadOp = .SDL_GPU_LOADOP_LOAD;
    stencil_store_op: SDL_GPUStoreOp = .SDL_GPU_STOREOP_STORE;
    cycle: b8 = false;
    clear_stencil: Uint8 = 0;
    mip_level: Uint8 = 0;
    layer: Uint8 = 0;
};

@c_layout
pub const SDL_GPUBlitInfo := struct {
    source: SDL_GPUBlitRegion = .{};
    destination: SDL_GPUBlitRegion = .{};
    load_op: SDL_GPULoadOp = .SDL_GPU_LOADOP_LOAD;
    clear_color: SDL_FColor = .{};
    flip_mode: SDL_FlipMode = .SDL_FLIP_NONE;
    filter: SDL_GPUFilter = .SDL_GPU_FILTER_NEAREST;
    cycle: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_GPUBufferBinding := struct {
    buffer: ?*mut SDL_GPUBuffer = .none;
    offset: Uint32 = 0;
};

@c_layout
pub const SDL_GPUTextureSamplerBinding := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    sampler: ?*mut SDL_GPUSampler = .none;
};

@c_layout
pub const SDL_GPUStorageBufferReadWriteBinding := struct {
    buffer: ?*mut SDL_GPUBuffer = .none;
    cycle: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_layout
pub const SDL_GPUStorageTextureReadWriteBinding := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: Uint32 = 0;
    layer: Uint32 = 0;
    cycle: b8 = false;
    padding1: Uint8 = 0;
    padding2: Uint8 = 0;
    padding3: Uint8 = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_GPUSupportsShaderFormats: fn(format_flags: SDL_GPUShaderFormat, name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GPUSupportsProperties: fn(props: SDL_PropertiesID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUDevice: fn(format_flags: SDL_GPUShaderFormat, debug_mode: b8, name: ?*u8) -> ?*mut SDL_GPUDevice;

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUDeviceWithProperties: fn(props: SDL_PropertiesID) -> ?*mut SDL_GPUDevice;

pub const SDL_PROP_GPU_DEVICE_CREATE_DEBUGMODE_BOOLEAN: *u8 = "SDL.gpu.device.create.debugmode";
pub const SDL_PROP_GPU_DEVICE_CREATE_PREFERLOWPOWER_BOOLEAN: *u8 = "SDL.gpu.device.create.preferlowpower";
pub const SDL_PROP_GPU_DEVICE_CREATE_VERBOSE_BOOLEAN: *u8 = "SDL.gpu.device.create.verbose";
pub const SDL_PROP_GPU_DEVICE_CREATE_NAME_STRING: *u8 = "SDL.gpu.device.create.name";
pub const SDL_PROP_GPU_DEVICE_CREATE_FEATURE_CLIP_DISTANCE_BOOLEAN: *u8 = "SDL.gpu.device.create.feature.clip_distance";
pub const SDL_PROP_GPU_DEVICE_CREATE_FEATURE_DEPTH_CLAMPING_BOOLEAN: *u8 = "SDL.gpu.device.create.feature.depth_clamping";
pub const SDL_PROP_GPU_DEVICE_CREATE_FEATURE_INDIRECT_DRAW_FIRST_INSTANCE_BOOLEAN: *u8 = "SDL.gpu.device.create.feature.indirect_draw_first_instance";
pub const SDL_PROP_GPU_DEVICE_CREATE_FEATURE_ANISOTROPY_BOOLEAN: *u8 = "SDL.gpu.device.create.feature.anisotropy";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_PRIVATE_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.private";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_SPIRV_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.spirv";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_DXBC_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.dxbc";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_DXIL_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.dxil";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_MSL_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.msl";
pub const SDL_PROP_GPU_DEVICE_CREATE_SHADERS_METALLIB_BOOLEAN: *u8 = "SDL.gpu.device.create.shaders.metallib";
pub const SDL_PROP_GPU_DEVICE_CREATE_D3D12_ALLOW_FEWER_RESOURCE_SLOTS_BOOLEAN: *u8 = "SDL.gpu.device.create.d3d12.allowtier1resourcebinding";
pub const SDL_PROP_GPU_DEVICE_CREATE_D3D12_SEMANTIC_NAME_STRING: *u8 = "SDL.gpu.device.create.d3d12.semantic";
pub const SDL_PROP_GPU_DEVICE_CREATE_D3D12_AGILITY_SDK_VERSION_NUMBER: *u8 = "SDL.gpu.device.create.d3d12.agility_sdk_version";
pub const SDL_PROP_GPU_DEVICE_CREATE_D3D12_AGILITY_SDK_PATH_STRING: *u8 = "SDL.gpu.device.create.d3d12.agility_sdk_path";
pub const SDL_PROP_GPU_DEVICE_CREATE_VULKAN_REQUIRE_HARDWARE_ACCELERATION_BOOLEAN: *u8 = "SDL.gpu.device.create.vulkan.requirehardwareacceleration";
pub const SDL_PROP_GPU_DEVICE_CREATE_VULKAN_OPTIONS_POINTER: *u8 = "SDL.gpu.device.create.vulkan.options";
pub const SDL_PROP_GPU_DEVICE_CREATE_METAL_ALLOW_MACFAMILY1_BOOLEAN: *u8 = "SDL.gpu.device.create.metal.allowmacfamily1";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_ENABLE_BOOLEAN: *u8 = "SDL.gpu.device.create.xr.enable";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_INSTANCE_POINTER: *u8 = "SDL.gpu.device.create.xr.instance_out";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_SYSTEM_ID_POINTER: *u8 = "SDL.gpu.device.create.xr.system_id_out";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_VERSION_NUMBER: *u8 = "SDL.gpu.device.create.xr.version";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_FORM_FACTOR_NUMBER: *u8 = "SDL.gpu.device.create.xr.form_factor";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_EXTENSION_COUNT_NUMBER: *u8 = "SDL.gpu.device.create.xr.extensions.count";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_EXTENSION_NAMES_POINTER: *u8 = "SDL.gpu.device.create.xr.extensions.names";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_LAYER_COUNT_NUMBER: *u8 = "SDL.gpu.device.create.xr.layers.count";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_LAYER_NAMES_POINTER: *u8 = "SDL.gpu.device.create.xr.layers.names";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_APPLICATION_NAME_STRING: *u8 = "SDL.gpu.device.create.xr.application.name";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_APPLICATION_VERSION_NUMBER: *u8 = "SDL.gpu.device.create.xr.application.version";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_ENGINE_NAME_STRING: *u8 = "SDL.gpu.device.create.xr.engine.name";
pub const SDL_PROP_GPU_DEVICE_CREATE_XR_ENGINE_VERSION_NUMBER: *u8 = "SDL.gpu.device.create.xr.engine.version";

@c_layout
pub const SDL_GPUVulkanOptions := struct {
    vulkan_api_version: Uint32 = 0;
    feature_list: ?*mut u8 = .none;
    vulkan_10_physical_device_features: ?*mut u8 = .none;
    device_extension_count: Uint32 = 0;
    device_extension_names: ?*mut ?*u8 = .none;
    instance_extension_count: Uint32 = 0;
    instance_extension_names: ?*mut ?*u8 = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_DestroyGPUDevice: fn(device: ?*mut SDL_GPUDevice);

@c_import(.{ library = "sdl" })
pub const SDL_GetNumGPUDrivers: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUDriver: fn(index: c_int) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUDeviceDriver: fn(device: ?*mut SDL_GPUDevice) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUShaderFormats: fn(device: ?*mut SDL_GPUDevice) -> SDL_GPUShaderFormat;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUDeviceProperties: fn(device: ?*mut SDL_GPUDevice) -> SDL_PropertiesID;

pub const SDL_PROP_GPU_DEVICE_NAME_STRING: *u8 = "SDL.gpu.device.name";
pub const SDL_PROP_GPU_DEVICE_DRIVER_NAME_STRING: *u8 = "SDL.gpu.device.driver_name";
pub const SDL_PROP_GPU_DEVICE_DRIVER_VERSION_STRING: *u8 = "SDL.gpu.device.driver_version";
pub const SDL_PROP_GPU_DEVICE_DRIVER_INFO_STRING: *u8 = "SDL.gpu.device.driver_info";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUComputePipeline: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUComputePipelineCreateInfo,
) -> ?*mut SDL_GPUComputePipeline;

pub const SDL_PROP_GPU_COMPUTEPIPELINE_CREATE_NAME_STRING: *u8 = "SDL.gpu.computepipeline.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUGraphicsPipeline: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUGraphicsPipelineCreateInfo,
) -> ?*mut SDL_GPUGraphicsPipeline;

pub const SDL_PROP_GPU_GRAPHICSPIPELINE_CREATE_NAME_STRING: *u8 = "SDL.gpu.graphicspipeline.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUSampler: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUSamplerCreateInfo,
) -> ?*mut SDL_GPUSampler;

pub const SDL_PROP_GPU_SAMPLER_CREATE_NAME_STRING: *u8 = "SDL.gpu.sampler.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUShader: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUShaderCreateInfo,
) -> ?*mut SDL_GPUShader;

pub const SDL_PROP_GPU_SHADER_CREATE_NAME_STRING: *u8 = "SDL.gpu.shader.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUTexture: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUTextureCreateInfo,
) -> ?*mut SDL_GPUTexture;

pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_R_FLOAT: *u8 = "SDL.gpu.texture.create.d3d12.clear.r";
pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_G_FLOAT: *u8 = "SDL.gpu.texture.create.d3d12.clear.g";
pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_B_FLOAT: *u8 = "SDL.gpu.texture.create.d3d12.clear.b";
pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_A_FLOAT: *u8 = "SDL.gpu.texture.create.d3d12.clear.a";
pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_DEPTH_FLOAT: *u8 = "SDL.gpu.texture.create.d3d12.clear.depth";
pub const SDL_PROP_GPU_TEXTURE_CREATE_D3D12_CLEAR_STENCIL_NUMBER: *u8 = "SDL.gpu.texture.create.d3d12.clear.stencil";
pub const SDL_PROP_GPU_TEXTURE_CREATE_NAME_STRING: *u8 = "SDL.gpu.texture.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUBuffer: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUBufferCreateInfo,
) -> ?*mut SDL_GPUBuffer;

pub const SDL_PROP_GPU_BUFFER_CREATE_NAME_STRING: *u8 = "SDL.gpu.buffer.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPUTransferBuffer: fn(
    device: ?*mut SDL_GPUDevice,
    createinfo: ?*SDL_GPUTransferBufferCreateInfo,
) -> ?*mut SDL_GPUTransferBuffer;

pub const SDL_PROP_GPU_TRANSFERBUFFER_CREATE_NAME_STRING: *u8 = "SDL.gpu.transferbuffer.create.name";

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUBufferName: fn(device: ?*mut SDL_GPUDevice, buffer: ?*mut SDL_GPUBuffer, text: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUTextureName: fn(device: ?*mut SDL_GPUDevice, texture: ?*mut SDL_GPUTexture, text: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_InsertGPUDebugLabel: fn(command_buffer: ?*mut SDL_GPUCommandBuffer, text: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_PushGPUDebugGroup: fn(command_buffer: ?*mut SDL_GPUCommandBuffer, name: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_PopGPUDebugGroup: fn(command_buffer: ?*mut SDL_GPUCommandBuffer);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUTexture: fn(device: ?*mut SDL_GPUDevice, texture: ?*mut SDL_GPUTexture);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUSampler: fn(device: ?*mut SDL_GPUDevice, sampler: ?*mut SDL_GPUSampler);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUBuffer: fn(device: ?*mut SDL_GPUDevice, buffer: ?*mut SDL_GPUBuffer);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUTransferBuffer: fn(device: ?*mut SDL_GPUDevice, transfer_buffer: ?*mut SDL_GPUTransferBuffer);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUComputePipeline: fn(
    device: ?*mut SDL_GPUDevice,
    compute_pipeline: ?*mut SDL_GPUComputePipeline,
);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUShader: fn(device: ?*mut SDL_GPUDevice, shader: ?*mut SDL_GPUShader);

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUGraphicsPipeline: fn(
    device: ?*mut SDL_GPUDevice,
    graphics_pipeline: ?*mut SDL_GPUGraphicsPipeline,
);

@c_import(.{ library = "sdl" })
pub const SDL_AcquireGPUCommandBuffer: fn(device: ?*mut SDL_GPUDevice) -> ?*mut SDL_GPUCommandBuffer;

@c_import(.{ library = "sdl" })
pub const SDL_PushGPUVertexUniformData: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    slot_index: Uint32,
    data: ?*u8,
    length: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_PushGPUFragmentUniformData: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    slot_index: Uint32,
    data: ?*u8,
    length: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_PushGPUComputeUniformData: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    slot_index: Uint32,
    data: ?*u8,
    length: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BeginGPURenderPass: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    color_target_infos: ?*SDL_GPUColorTargetInfo,
    num_color_targets: Uint32,
    depth_stencil_target_info: ?*SDL_GPUDepthStencilTargetInfo,
) -> ?*mut SDL_GPURenderPass;

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUGraphicsPipeline: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    graphics_pipeline: ?*mut SDL_GPUGraphicsPipeline,
);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUViewport: fn(render_pass: ?*mut SDL_GPURenderPass, viewport: ?*SDL_GPUViewport);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUScissor: fn(render_pass: ?*mut SDL_GPURenderPass, scissor: ?*SDL_Rect);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUBlendConstants: fn(render_pass: ?*mut SDL_GPURenderPass, blend_constants: SDL_FColor);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUStencilReference: fn(render_pass: ?*mut SDL_GPURenderPass, reference: Uint8);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUVertexBuffers: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    bindings: ?*SDL_GPUBufferBinding,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUIndexBuffer: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    binding: ?*SDL_GPUBufferBinding,
    index_element_size: SDL_GPUIndexElementSize,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUVertexSamplers: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    texture_sampler_bindings: ?*SDL_GPUTextureSamplerBinding,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUVertexStorageTextures: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    storage_textures: ?*?*mut SDL_GPUTexture,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUVertexStorageBuffers: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    storage_buffers: ?*?*mut SDL_GPUBuffer,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUFragmentSamplers: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    texture_sampler_bindings: ?*SDL_GPUTextureSamplerBinding,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUFragmentStorageTextures: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    storage_textures: ?*?*mut SDL_GPUTexture,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUFragmentStorageBuffers: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    first_slot: Uint32,
    storage_buffers: ?*?*mut SDL_GPUBuffer,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DrawGPUIndexedPrimitives: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    num_indices: Uint32,
    num_instances: Uint32,
    first_index: Uint32,
    vertex_offset: Sint32,
    first_instance: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DrawGPUPrimitives: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    num_vertices: Uint32,
    num_instances: Uint32,
    first_vertex: Uint32,
    first_instance: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DrawGPUPrimitivesIndirect: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    buffer: ?*mut SDL_GPUBuffer,
    offset: Uint32,
    draw_count: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DrawGPUIndexedPrimitivesIndirect: fn(
    render_pass: ?*mut SDL_GPURenderPass,
    buffer: ?*mut SDL_GPUBuffer,
    offset: Uint32,
    draw_count: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_EndGPURenderPass: fn(render_pass: ?*mut SDL_GPURenderPass);

@c_import(.{ library = "sdl" })
pub const SDL_BeginGPUComputePass: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    storage_texture_bindings: ?*SDL_GPUStorageTextureReadWriteBinding,
    num_storage_texture_bindings: Uint32,
    storage_buffer_bindings: ?*SDL_GPUStorageBufferReadWriteBinding,
    num_storage_buffer_bindings: Uint32,
) -> ?*mut SDL_GPUComputePass;

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUComputePipeline: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    compute_pipeline: ?*mut SDL_GPUComputePipeline,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUComputeSamplers: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    first_slot: Uint32,
    texture_sampler_bindings: ?*SDL_GPUTextureSamplerBinding,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUComputeStorageTextures: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    first_slot: Uint32,
    storage_textures: ?*?*mut SDL_GPUTexture,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_BindGPUComputeStorageBuffers: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    first_slot: Uint32,
    storage_buffers: ?*?*mut SDL_GPUBuffer,
    num_bindings: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DispatchGPUCompute: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    groupcount_x: Uint32,
    groupcount_y: Uint32,
    groupcount_z: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_DispatchGPUComputeIndirect: fn(
    compute_pass: ?*mut SDL_GPUComputePass,
    buffer: ?*mut SDL_GPUBuffer,
    offset: Uint32,
);

@c_import(.{ library = "sdl" })
pub const SDL_EndGPUComputePass: fn(compute_pass: ?*mut SDL_GPUComputePass);

@c_import(.{ library = "sdl" })
pub const SDL_MapGPUTransferBuffer: fn(
    device: ?*mut SDL_GPUDevice,
    transfer_buffer: ?*mut SDL_GPUTransferBuffer,
    cycle: b8,
) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_UnmapGPUTransferBuffer: fn(device: ?*mut SDL_GPUDevice, transfer_buffer: ?*mut SDL_GPUTransferBuffer);

@c_import(.{ library = "sdl" })
pub const SDL_BeginGPUCopyPass: fn(command_buffer: ?*mut SDL_GPUCommandBuffer) -> ?*mut SDL_GPUCopyPass;

@c_import(.{ library = "sdl" })
pub const SDL_UploadToGPUTexture: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUTextureTransferInfo,
    destination: ?*SDL_GPUTextureRegion,
    cycle: b8,
);

@c_import(.{ library = "sdl" })
pub const SDL_UploadToGPUBuffer: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUTransferBufferLocation,
    destination: ?*SDL_GPUBufferRegion,
    cycle: b8,
);

@c_import(.{ library = "sdl" })
pub const SDL_CopyGPUTextureToTexture: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUTextureLocation,
    destination: ?*SDL_GPUTextureLocation,
    w: Uint32,
    h: Uint32,
    d: Uint32,
    cycle: b8,
);

@c_import(.{ library = "sdl" })
pub const SDL_CopyGPUBufferToBuffer: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUBufferLocation,
    destination: ?*SDL_GPUBufferLocation,
    size: Uint32,
    cycle: b8,
);

@c_import(.{ library = "sdl" })
pub const SDL_DownloadFromGPUTexture: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUTextureRegion,
    destination: ?*SDL_GPUTextureTransferInfo,
);

@c_import(.{ library = "sdl" })
pub const SDL_DownloadFromGPUBuffer: fn(
    copy_pass: ?*mut SDL_GPUCopyPass,
    source: ?*SDL_GPUBufferRegion,
    destination: ?*SDL_GPUTransferBufferLocation,
);

@c_import(.{ library = "sdl" })
pub const SDL_EndGPUCopyPass: fn(copy_pass: ?*mut SDL_GPUCopyPass);

@c_import(.{ library = "sdl" })
pub const SDL_GenerateMipmapsForGPUTexture: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    texture: ?*mut SDL_GPUTexture,
);

@c_import(.{ library = "sdl" })
pub const SDL_BlitGPUTexture: fn(command_buffer: ?*mut SDL_GPUCommandBuffer, info: ?*SDL_GPUBlitInfo);

@c_import(.{ library = "sdl" })
pub const SDL_WindowSupportsGPUSwapchainComposition: fn(
    device: ?*mut SDL_GPUDevice,
    window: ?*mut SDL_Window,
    swapchain_composition: SDL_GPUSwapchainComposition,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WindowSupportsGPUPresentMode: fn(
    device: ?*mut SDL_GPUDevice,
    window: ?*mut SDL_Window,
    present_mode: SDL_GPUPresentMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ClaimWindowForGPUDevice: fn(device: ?*mut SDL_GPUDevice, window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseWindowFromGPUDevice: fn(device: ?*mut SDL_GPUDevice, window: ?*mut SDL_Window);

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUSwapchainParameters: fn(
    device: ?*mut SDL_GPUDevice,
    window: ?*mut SDL_Window,
    swapchain_composition: SDL_GPUSwapchainComposition,
    present_mode: SDL_GPUPresentMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPUAllowedFramesInFlight: fn(device: ?*mut SDL_GPUDevice, allowed_frames_in_flight: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUSwapchainTextureFormat: fn(
    device: ?*mut SDL_GPUDevice,
    window: ?*mut SDL_Window,
) -> SDL_GPUTextureFormat;

@c_import(.{ library = "sdl" })
pub const SDL_AcquireGPUSwapchainTexture: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    window: ?*mut SDL_Window,
    swapchain_texture: ?*mut ?*mut SDL_GPUTexture,
    swapchain_texture_width: ?*mut Uint32,
    swapchain_texture_height: ?*mut Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitForGPUSwapchain: fn(device: ?*mut SDL_GPUDevice, window: ?*mut SDL_Window) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitAndAcquireGPUSwapchainTexture: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
    window: ?*mut SDL_Window,
    swapchain_texture: ?*mut ?*mut SDL_GPUTexture,
    swapchain_texture_width: ?*mut Uint32,
    swapchain_texture_height: ?*mut Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SubmitGPUCommandBuffer: fn(command_buffer: ?*mut SDL_GPUCommandBuffer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SubmitGPUCommandBufferAndAcquireFence: fn(
    command_buffer: ?*mut SDL_GPUCommandBuffer,
) -> ?*mut SDL_GPUFence;

@c_import(.{ library = "sdl" })
pub const SDL_CancelGPUCommandBuffer: fn(command_buffer: ?*mut SDL_GPUCommandBuffer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitForGPUIdle: fn(device: ?*mut SDL_GPUDevice) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitForGPUFences: fn(
    device: ?*mut SDL_GPUDevice,
    wait_all: b8,
    fences: ?*?*mut SDL_GPUFence,
    num_fences: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_QueryGPUFence: fn(device: ?*mut SDL_GPUDevice, fence: ?*mut SDL_GPUFence) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReleaseGPUFence: fn(device: ?*mut SDL_GPUDevice, fence: ?*mut SDL_GPUFence);

@c_import(.{ library = "sdl" })
pub const SDL_GPUTextureFormatTexelBlockSize: fn(format: SDL_GPUTextureFormat) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GPUTextureSupportsFormat: fn(
    device: ?*mut SDL_GPUDevice,
    format: SDL_GPUTextureFormat,
    type: SDL_GPUTextureType,
    usage: SDL_GPUTextureUsageFlags,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GPUTextureSupportsSampleCount: fn(
    device: ?*mut SDL_GPUDevice,
    format: SDL_GPUTextureFormat,
    sample_count: SDL_GPUSampleCount,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CalculateGPUTextureFormatSize: fn(
    format: SDL_GPUTextureFormat,
    width: Uint32,
    height: Uint32,
    depth_or_layer_count: Uint32,
) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetPixelFormatFromGPUTextureFormat: fn(format: SDL_GPUTextureFormat) -> SDL_PixelFormat;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPUTextureFormatFromPixelFormat: fn(format: SDL_PixelFormat) -> SDL_GPUTextureFormat;

@opaque
pub const SDL_Haptic := struct {};

pub const SDL_HAPTIC_INFINITY: c_uint = 4294967295;
pub const SDL_HapticEffectType := Uint16;
pub const SDL_HAPTIC_CONSTANT: c_uint = 1;
pub const SDL_HAPTIC_SINE: c_uint = 2;
pub const SDL_HAPTIC_SQUARE: c_uint = 4;
pub const SDL_HAPTIC_TRIANGLE: c_uint = 8;
pub const SDL_HAPTIC_SAWTOOTHUP: c_uint = 16;
pub const SDL_HAPTIC_SAWTOOTHDOWN: c_uint = 32;
pub const SDL_HAPTIC_RAMP: c_uint = 64;
pub const SDL_HAPTIC_SPRING: c_uint = 128;
pub const SDL_HAPTIC_DAMPER: c_uint = 256;
pub const SDL_HAPTIC_INERTIA: c_uint = 512;
pub const SDL_HAPTIC_FRICTION: c_uint = 1024;
pub const SDL_HAPTIC_LEFTRIGHT: c_uint = 2048;
pub const SDL_HAPTIC_RESERVED1: c_uint = 4096;
pub const SDL_HAPTIC_RESERVED2: c_uint = 8192;
pub const SDL_HAPTIC_RESERVED3: c_uint = 16384;
pub const SDL_HAPTIC_CUSTOM: c_uint = 32768;
pub const SDL_HAPTIC_GAIN: c_uint = 65536;
pub const SDL_HAPTIC_AUTOCENTER: c_uint = 131072;
pub const SDL_HAPTIC_STATUS: c_uint = 262144;
pub const SDL_HAPTIC_PAUSE: c_uint = 524288;
pub const SDL_HapticDirectionType := Uint8;
pub const SDL_HAPTIC_POLAR: c_int = 0;
pub const SDL_HAPTIC_CARTESIAN: c_int = 1;
pub const SDL_HAPTIC_SPHERICAL: c_int = 2;
pub const SDL_HAPTIC_STEERING_AXIS: c_int = 3;
pub const SDL_HapticEffectID := c_int;

@c_layout
pub const SDL_HapticDirection := struct {
    type: SDL_HapticDirectionType = 0;
    dir: Sint32[3] = .{};
};

@c_layout
pub const SDL_HapticConstant := struct {
    type: SDL_HapticEffectType = 0;
    direction: SDL_HapticDirection = .{};
    length: Uint32 = 0;
    delay: Uint16 = 0;
    button: Uint16 = 0;
    interval: Uint16 = 0;
    level: Sint16 = 0;
    attack_length: Uint16 = 0;
    attack_level: Uint16 = 0;
    fade_length: Uint16 = 0;
    fade_level: Uint16 = 0;
};

@c_layout
pub const SDL_HapticPeriodic := struct {
    type: SDL_HapticEffectType = 0;
    direction: SDL_HapticDirection = .{};
    length: Uint32 = 0;
    delay: Uint16 = 0;
    button: Uint16 = 0;
    interval: Uint16 = 0;
    period: Uint16 = 0;
    magnitude: Sint16 = 0;
    offset: Sint16 = 0;
    phase: Uint16 = 0;
    attack_length: Uint16 = 0;
    attack_level: Uint16 = 0;
    fade_length: Uint16 = 0;
    fade_level: Uint16 = 0;
};

@c_layout
pub const SDL_HapticCondition := struct {
    type: SDL_HapticEffectType = 0;
    direction: SDL_HapticDirection = .{};
    length: Uint32 = 0;
    delay: Uint16 = 0;
    button: Uint16 = 0;
    interval: Uint16 = 0;
    right_sat: Uint16[3] = .{};
    left_sat: Uint16[3] = .{};
    right_coeff: Sint16[3] = .{};
    left_coeff: Sint16[3] = .{};
    deadband: Uint16[3] = .{};
    center: Sint16[3] = .{};
};

@c_layout
pub const SDL_HapticRamp := struct {
    type: SDL_HapticEffectType = 0;
    direction: SDL_HapticDirection = .{};
    length: Uint32 = 0;
    delay: Uint16 = 0;
    button: Uint16 = 0;
    interval: Uint16 = 0;
    start: Sint16 = 0;
    end: Sint16 = 0;
    attack_length: Uint16 = 0;
    attack_level: Uint16 = 0;
    fade_length: Uint16 = 0;
    fade_level: Uint16 = 0;
};

@c_layout
pub const SDL_HapticLeftRight := struct {
    type: SDL_HapticEffectType = 0;
    length: Uint32 = 0;
    large_magnitude: Uint16 = 0;
    small_magnitude: Uint16 = 0;
};

@c_layout
pub const SDL_HapticCustom := struct {
    type: SDL_HapticEffectType = 0;
    direction: SDL_HapticDirection = .{};
    length: Uint32 = 0;
    delay: Uint16 = 0;
    button: Uint16 = 0;
    interval: Uint16 = 0;
    channels: Uint8 = 0;
    period: Uint16 = 0;
    samples: Uint16 = 0;
    data: ?*mut Uint16 = .none;
    attack_length: Uint16 = 0;
    attack_level: Uint16 = 0;
    fade_length: Uint16 = 0;
    fade_level: Uint16 = 0;
};

@c_union
pub const SDL_HapticEffect := union {
    type: SDL_HapticEffectType;
    constant: SDL_HapticConstant;
    periodic: SDL_HapticPeriodic;
    condition: SDL_HapticCondition;
    ramp: SDL_HapticRamp;
    leftright: SDL_HapticLeftRight;
    custom: SDL_HapticCustom;
};

pub const SDL_HapticID := Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetHaptics: fn(count: ?*mut c_int) -> ?*mut SDL_HapticID;

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticNameForID: fn(instance_id: SDL_HapticID) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_OpenHaptic: fn(instance_id: SDL_HapticID) -> ?*mut SDL_Haptic;

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticFromID: fn(instance_id: SDL_HapticID) -> ?*mut SDL_Haptic;

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticID: fn(haptic: ?*mut SDL_Haptic) -> SDL_HapticID;

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticName: fn(haptic: ?*mut SDL_Haptic) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_IsMouseHaptic: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_OpenHapticFromMouse: fn() -> ?*mut SDL_Haptic;

@c_import(.{ library = "sdl" })
pub const SDL_IsJoystickHaptic: fn(joystick: ?*mut SDL_Joystick) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_OpenHapticFromJoystick: fn(joystick: ?*mut SDL_Joystick) -> ?*mut SDL_Haptic;

@c_import(.{ library = "sdl" })
pub const SDL_CloseHaptic: fn(haptic: ?*mut SDL_Haptic);

@c_import(.{ library = "sdl" })
pub const SDL_GetMaxHapticEffects: fn(haptic: ?*mut SDL_Haptic) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetMaxHapticEffectsPlaying: fn(haptic: ?*mut SDL_Haptic) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticFeatures: fn(haptic: ?*mut SDL_Haptic) -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_GetNumHapticAxes: fn(haptic: ?*mut SDL_Haptic) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_HapticEffectSupported: fn(haptic: ?*mut SDL_Haptic, effect: ?*SDL_HapticEffect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateHapticEffect: fn(haptic: ?*mut SDL_Haptic, effect: ?*SDL_HapticEffect) -> SDL_HapticEffectID;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateHapticEffect: fn(
    haptic: ?*mut SDL_Haptic,
    effect: SDL_HapticEffectID,
    data: ?*SDL_HapticEffect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RunHapticEffect: fn(haptic: ?*mut SDL_Haptic, effect: SDL_HapticEffectID, iterations: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StopHapticEffect: fn(haptic: ?*mut SDL_Haptic, effect: SDL_HapticEffectID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyHapticEffect: fn(haptic: ?*mut SDL_Haptic, effect: SDL_HapticEffectID);

@c_import(.{ library = "sdl" })
pub const SDL_GetHapticEffectStatus: fn(haptic: ?*mut SDL_Haptic, effect: SDL_HapticEffectID) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetHapticGain: fn(haptic: ?*mut SDL_Haptic, gain: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetHapticAutocenter: fn(haptic: ?*mut SDL_Haptic, autocenter: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PauseHaptic: fn(haptic: ?*mut SDL_Haptic) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResumeHaptic: fn(haptic: ?*mut SDL_Haptic) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StopHapticEffects: fn(haptic: ?*mut SDL_Haptic) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_HapticRumbleSupported: fn(haptic: ?*mut SDL_Haptic) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_InitHapticRumble: fn(haptic: ?*mut SDL_Haptic) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_PlayHapticRumble: fn(haptic: ?*mut SDL_Haptic, strength: c_float, length: Uint32) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StopHapticRumble: fn(haptic: ?*mut SDL_Haptic) -> b8;

@opaque
pub const SDL_hid_device := struct {};

pub const SDL_hid_bus_type := enum open u32 {
    SDL_HID_API_BUS_UNKNOWN = 0;
    SDL_HID_API_BUS_USB = 1;
    SDL_HID_API_BUS_BLUETOOTH = 2;
    SDL_HID_API_BUS_I2C = 3;
    SDL_HID_API_BUS_SPI = 4;
};

@c_layout
pub const SDL_hid_device_info := struct {
    path: ?*mut u8 = .none;
    vendor_id: c_ushort = 0;
    product_id: c_ushort = 0;
    serial_number: ?*mut c_int = .none;
    release_number: c_ushort = 0;
    manufacturer_string: ?*mut c_int = .none;
    product_string: ?*mut c_int = .none;
    usage_page: c_ushort = 0;
    usage: c_ushort = 0;
    interface_number: c_int = 0;
    interface_class: c_int = 0;
    interface_subclass: c_int = 0;
    interface_protocol: c_int = 0;
    bus_type: SDL_hid_bus_type = .SDL_HID_API_BUS_UNKNOWN;
    next: ?*mut SDL_hid_device_info = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_hid_init: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_exit: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_device_change_count: fn() -> Uint32;

@c_import(.{ library = "sdl" })
pub const SDL_hid_enumerate: fn(vendor_id: c_ushort, product_id: c_ushort) -> ?*mut SDL_hid_device_info;

@c_import(.{ library = "sdl" })
pub const SDL_hid_free_enumeration: fn(devs: ?*mut SDL_hid_device_info);

@c_import(.{ library = "sdl" })
pub const SDL_hid_open: fn(vendor_id: c_ushort, product_id: c_ushort, serial_number: ?*c_int) -> ?*mut SDL_hid_device;

@c_import(.{ library = "sdl" })
pub const SDL_hid_open_path: fn(path: ?*u8) -> ?*mut SDL_hid_device;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_properties: fn(dev: ?*mut SDL_hid_device) -> SDL_PropertiesID;

pub const SDL_PROP_HIDAPI_LIBUSB_DEVICE_HANDLE_POINTER: *u8 = "SDL.hidapi.libusb.device.handle";

@c_import(.{ library = "sdl" })
pub const SDL_hid_write: fn(dev: ?*mut SDL_hid_device, data: ?*u8, length: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_read_timeout: fn(
    dev: ?*mut SDL_hid_device,
    data: ?*mut u8,
    length: u64,
    milliseconds: c_int,
) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_read: fn(dev: ?*mut SDL_hid_device, data: ?*mut u8, length: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_set_nonblocking: fn(dev: ?*mut SDL_hid_device, nonblock: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_send_feature_report: fn(dev: ?*mut SDL_hid_device, data: ?*u8, length: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_feature_report: fn(dev: ?*mut SDL_hid_device, data: ?*mut u8, length: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_input_report: fn(dev: ?*mut SDL_hid_device, data: ?*mut u8, length: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_close: fn(dev: ?*mut SDL_hid_device) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_manufacturer_string: fn(dev: ?*mut SDL_hid_device, string: ?*mut c_int, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_product_string: fn(dev: ?*mut SDL_hid_device, string: ?*mut c_int, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_serial_number_string: fn(dev: ?*mut SDL_hid_device, string: ?*mut c_int, maxlen: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_indexed_string: fn(
    dev: ?*mut SDL_hid_device,
    string_index: c_int,
    string: ?*mut c_int,
    maxlen: u64,
) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_device_info: fn(dev: ?*mut SDL_hid_device) -> ?*mut SDL_hid_device_info;

@c_import(.{ library = "sdl" })
pub const SDL_hid_get_report_descriptor: fn(dev: ?*mut SDL_hid_device, buf: ?*mut u8, buf_size: u64) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_hid_ble_scan: fn(active: b8);

pub const SDL_HINT_ALLOW_ALT_TAB_WHILE_GRABBED: *u8 = "SDL_ALLOW_ALT_TAB_WHILE_GRABBED";
pub const SDL_HINT_ANDROID_ALLOW_RECREATE_ACTIVITY: *u8 = "SDL_ANDROID_ALLOW_RECREATE_ACTIVITY";
pub const SDL_HINT_ANDROID_BLOCK_ON_PAUSE: *u8 = "SDL_ANDROID_BLOCK_ON_PAUSE";
pub const SDL_HINT_ANDROID_LOW_LATENCY_AUDIO: *u8 = "SDL_ANDROID_LOW_LATENCY_AUDIO";
pub const SDL_HINT_ANDROID_AAUDIO_INPUT_PRESET: *u8 = "SDL_ANDROID_AAUDIO_INPUT_PRESET";
pub const SDL_HINT_ANDROID_TRAP_BACK_BUTTON: *u8 = "SDL_ANDROID_TRAP_BACK_BUTTON";
pub const SDL_HINT_ANDROID_ALLOW_PERSISTENT_FOLDER_ACCESS: *u8 = "SDL_ANDROID_ALLOW_PERSISTENT_FOLDER_ACCESS";
pub const SDL_HINT_APP_ID: *u8 = "SDL_APP_ID";
pub const SDL_HINT_APP_NAME: *u8 = "SDL_APP_NAME";
pub const SDL_HINT_APPLE_TV_CONTROLLER_UI_EVENTS: *u8 = "SDL_APPLE_TV_CONTROLLER_UI_EVENTS";
pub const SDL_HINT_APPLE_TV_REMOTE_ALLOW_ROTATION: *u8 = "SDL_APPLE_TV_REMOTE_ALLOW_ROTATION";
pub const SDL_HINT_AUDIO_ALSA_DEFAULT_DEVICE: *u8 = "SDL_AUDIO_ALSA_DEFAULT_DEVICE";
pub const SDL_HINT_AUDIO_ALSA_DEFAULT_PLAYBACK_DEVICE: *u8 = "SDL_AUDIO_ALSA_DEFAULT_PLAYBACK_DEVICE";
pub const SDL_HINT_AUDIO_ALSA_DEFAULT_RECORDING_DEVICE: *u8 = "SDL_AUDIO_ALSA_DEFAULT_RECORDING_DEVICE";
pub const SDL_HINT_AUDIO_CATEGORY: *u8 = "SDL_AUDIO_CATEGORY";
pub const SDL_HINT_AUDIO_CHANNELS: *u8 = "SDL_AUDIO_CHANNELS";
pub const SDL_HINT_AUDIO_DEVICE_APP_ICON_NAME: *u8 = "SDL_AUDIO_DEVICE_APP_ICON_NAME";
pub const SDL_HINT_AUDIO_DEVICE_SAMPLE_FRAMES: *u8 = "SDL_AUDIO_DEVICE_SAMPLE_FRAMES";
pub const SDL_HINT_AUDIO_DEVICE_STREAM_NAME: *u8 = "SDL_AUDIO_DEVICE_STREAM_NAME";
pub const SDL_HINT_AUDIO_DEVICE_STREAM_ROLE: *u8 = "SDL_AUDIO_DEVICE_STREAM_ROLE";
pub const SDL_HINT_AUDIO_DEVICE_RAW_STREAM: *u8 = "SDL_AUDIO_DEVICE_RAW_STREAM";
pub const SDL_HINT_AUDIO_DISK_INPUT_FILE: *u8 = "SDL_AUDIO_DISK_INPUT_FILE";
pub const SDL_HINT_AUDIO_DISK_OUTPUT_FILE: *u8 = "SDL_AUDIO_DISK_OUTPUT_FILE";
pub const SDL_HINT_AUDIO_DISK_TIMESCALE: *u8 = "SDL_AUDIO_DISK_TIMESCALE";
pub const SDL_HINT_AUDIO_DRIVER: *u8 = "SDL_AUDIO_DRIVER";
pub const SDL_HINT_AUDIO_DUCK_OTHERS: *u8 = "SDL_AUDIO_DUCK_OTHERS";
pub const SDL_HINT_AUDIO_DUMMY_TIMESCALE: *u8 = "SDL_AUDIO_DUMMY_TIMESCALE";
pub const SDL_HINT_AUDIO_FORMAT: *u8 = "SDL_AUDIO_FORMAT";
pub const SDL_HINT_AUDIO_FREQUENCY: *u8 = "SDL_AUDIO_FREQUENCY";
pub const SDL_HINT_AUDIO_INCLUDE_MONITORS: *u8 = "SDL_AUDIO_INCLUDE_MONITORS";
pub const SDL_HINT_AUTO_UPDATE_JOYSTICKS: *u8 = "SDL_AUTO_UPDATE_JOYSTICKS";
pub const SDL_HINT_AUTO_UPDATE_SENSORS: *u8 = "SDL_AUTO_UPDATE_SENSORS";
pub const SDL_HINT_BMP_SAVE_LEGACY_FORMAT: *u8 = "SDL_BMP_SAVE_LEGACY_FORMAT";
pub const SDL_HINT_CAMERA_DRIVER: *u8 = "SDL_CAMERA_DRIVER";
pub const SDL_HINT_CPU_FEATURE_MASK: *u8 = "SDL_CPU_FEATURE_MASK";
pub const SDL_HINT_JOYSTICK_DIRECTINPUT: *u8 = "SDL_JOYSTICK_DIRECTINPUT";
pub const SDL_HINT_FILE_DIALOG_DRIVER: *u8 = "SDL_FILE_DIALOG_DRIVER";
pub const SDL_HINT_DISPLAY_USABLE_BOUNDS: *u8 = "SDL_DISPLAY_USABLE_BOUNDS";
pub const SDL_HINT_DOS_ALLOW_DIRECT_FRAMEBUFFER: *u8 = "SDL_DOS_ALLOW_DIRECT_FRAMEBUFFER";
pub const SDL_HINT_INVALID_PARAM_CHECKS: *u8 = "SDL_INVALID_PARAM_CHECKS";
pub const SDL_HINT_EMSCRIPTEN_ASYNCIFY: *u8 = "SDL_EMSCRIPTEN_ASYNCIFY";
pub const SDL_HINT_EMSCRIPTEN_CANVAS_SELECTOR: *u8 = "SDL_EMSCRIPTEN_CANVAS_SELECTOR";
pub const SDL_HINT_EMSCRIPTEN_KEYBOARD_ELEMENT: *u8 = "SDL_EMSCRIPTEN_KEYBOARD_ELEMENT";
pub const SDL_HINT_ENABLE_SCREEN_KEYBOARD: *u8 = "SDL_ENABLE_SCREEN_KEYBOARD";
pub const SDL_HINT_ENABLE_STEAM_SCREEN_KEYBOARD: *u8 = "SDL_ENABLE_STEAM_SCREEN_KEYBOARD";
pub const SDL_HINT_EVDEV_DEVICES: *u8 = "SDL_EVDEV_DEVICES";
pub const SDL_HINT_EVENT_LOGGING: *u8 = "SDL_EVENT_LOGGING";
pub const SDL_HINT_FORCE_RAISEWINDOW: *u8 = "SDL_FORCE_RAISEWINDOW";
pub const SDL_HINT_FRAMEBUFFER_ACCELERATION: *u8 = "SDL_FRAMEBUFFER_ACCELERATION";
pub const SDL_HINT_GAMECONTROLLERCONFIG: *u8 = "SDL_GAMECONTROLLERCONFIG";
pub const SDL_HINT_GAMECONTROLLERCONFIG_FILE: *u8 = "SDL_GAMECONTROLLERCONFIG_FILE";
pub const SDL_HINT_GAMECONTROLLERTYPE: *u8 = "SDL_GAMECONTROLLERTYPE";
pub const SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES: *u8 = "SDL_GAMECONTROLLER_IGNORE_DEVICES";
pub const SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT: *u8 = "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT";
pub const SDL_HINT_GAMECONTROLLER_SENSOR_FUSION: *u8 = "SDL_GAMECONTROLLER_SENSOR_FUSION";
pub const SDL_HINT_GDK_TEXTINPUT_DEFAULT_TEXT: *u8 = "SDL_GDK_TEXTINPUT_DEFAULT_TEXT";
pub const SDL_HINT_GDK_TEXTINPUT_DESCRIPTION: *u8 = "SDL_GDK_TEXTINPUT_DESCRIPTION";
pub const SDL_HINT_GDK_TEXTINPUT_MAX_LENGTH: *u8 = "SDL_GDK_TEXTINPUT_MAX_LENGTH";
pub const SDL_HINT_GDK_TEXTINPUT_SCOPE: *u8 = "SDL_GDK_TEXTINPUT_SCOPE";
pub const SDL_HINT_GDK_TEXTINPUT_TITLE: *u8 = "SDL_GDK_TEXTINPUT_TITLE";
pub const SDL_HINT_HIDAPI_LIBUSB: *u8 = "SDL_HIDAPI_LIBUSB";
pub const SDL_HINT_HIDAPI_LIBUSB_GAMECUBE: *u8 = "SDL_HIDAPI_LIBUSB_GAMECUBE";
pub const SDL_HINT_HIDAPI_LIBUSB_WHITELIST: *u8 = "SDL_HIDAPI_LIBUSB_WHITELIST";
pub const SDL_HINT_HIDAPI_UDEV: *u8 = "SDL_HIDAPI_UDEV";
pub const SDL_HINT_GPU_DRIVER: *u8 = "SDL_GPU_DRIVER";
pub const SDL_HINT_OPENXR_LIBRARY: *u8 = "SDL_OPENXR_LIBRARY";
pub const SDL_HINT_HIDAPI_ENUMERATE_ONLY_CONTROLLERS: *u8 = "SDL_HIDAPI_ENUMERATE_ONLY_CONTROLLERS";
pub const SDL_HINT_HIDAPI_IGNORE_DEVICES: *u8 = "SDL_HIDAPI_IGNORE_DEVICES";
pub const SDL_HINT_IME_IMPLEMENTED_UI: *u8 = "SDL_IME_IMPLEMENTED_UI";
pub const SDL_HINT_IOS_HIDE_HOME_INDICATOR: *u8 = "SDL_IOS_HIDE_HOME_INDICATOR";
pub const SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS: *u8 = "SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS";
pub const SDL_HINT_JOYSTICK_ARCADESTICK_DEVICES: *u8 = "SDL_JOYSTICK_ARCADESTICK_DEVICES";
pub const SDL_HINT_JOYSTICK_ARCADESTICK_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_ARCADESTICK_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_BLACKLIST_DEVICES: *u8 = "SDL_JOYSTICK_BLACKLIST_DEVICES";
pub const SDL_HINT_JOYSTICK_BLACKLIST_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_BLACKLIST_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_DEVICE: *u8 = "SDL_JOYSTICK_DEVICE";
pub const SDL_HINT_JOYSTICK_DRUM_DEVICES: *u8 = "SDL_JOYSTICK_DRUM_DEVICES";
pub const SDL_HINT_JOYSTICK_ENHANCED_REPORTS: *u8 = "SDL_JOYSTICK_ENHANCED_REPORTS";
pub const SDL_HINT_JOYSTICK_FLIGHTSTICK_DEVICES: *u8 = "SDL_JOYSTICK_FLIGHTSTICK_DEVICES";
pub const SDL_HINT_JOYSTICK_FLIGHTSTICK_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_FLIGHTSTICK_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_GAMEINPUT: *u8 = "SDL_JOYSTICK_GAMEINPUT";
pub const SDL_HINT_JOYSTICK_GAMEINPUT_RAW: *u8 = "SDL_JOYSTICK_GAMEINPUT_RAW";
pub const SDL_HINT_JOYSTICK_GAMECUBE_DEVICES: *u8 = "SDL_JOYSTICK_GAMECUBE_DEVICES";
pub const SDL_HINT_JOYSTICK_GAMECUBE_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_GAMECUBE_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_GUITAR_DEVICES: *u8 = "SDL_JOYSTICK_GUITAR_DEVICES";
pub const SDL_HINT_JOYSTICK_HIDAPI: *u8 = "SDL_JOYSTICK_HIDAPI";
pub const SDL_HINT_JOYSTICK_HIDAPI_COMBINE_JOY_CONS: *u8 = "SDL_JOYSTICK_HIDAPI_COMBINE_JOY_CONS";
pub const SDL_HINT_JOYSTICK_HIDAPI_GAMECUBE: *u8 = "SDL_JOYSTICK_HIDAPI_GAMECUBE";
pub const SDL_HINT_JOYSTICK_HIDAPI_GAMECUBE_RUMBLE_BRAKE: *u8 = "SDL_JOYSTICK_HIDAPI_GAMECUBE_RUMBLE_BRAKE";
pub const SDL_HINT_JOYSTICK_HIDAPI_JOY_CONS: *u8 = "SDL_JOYSTICK_HIDAPI_JOY_CONS";
pub const SDL_HINT_JOYSTICK_HIDAPI_JOYCON_HOME_LED: *u8 = "SDL_JOYSTICK_HIDAPI_JOYCON_HOME_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_LUNA: *u8 = "SDL_JOYSTICK_HIDAPI_LUNA";
pub const SDL_HINT_JOYSTICK_HIDAPI_NINTENDO_CLASSIC: *u8 = "SDL_JOYSTICK_HIDAPI_NINTENDO_CLASSIC";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS3: *u8 = "SDL_JOYSTICK_HIDAPI_PS3";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS3_SIXAXIS_DRIVER: *u8 = "SDL_JOYSTICK_HIDAPI_PS3_SIXAXIS_DRIVER";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS4: *u8 = "SDL_JOYSTICK_HIDAPI_PS4";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS4_REPORT_INTERVAL: *u8 = "SDL_JOYSTICK_HIDAPI_PS4_REPORT_INTERVAL";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS5: *u8 = "SDL_JOYSTICK_HIDAPI_PS5";
pub const SDL_HINT_JOYSTICK_HIDAPI_PS5_PLAYER_LED: *u8 = "SDL_JOYSTICK_HIDAPI_PS5_PLAYER_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_SHIELD: *u8 = "SDL_JOYSTICK_HIDAPI_SHIELD";
pub const SDL_HINT_JOYSTICK_HIDAPI_STADIA: *u8 = "SDL_JOYSTICK_HIDAPI_STADIA";
pub const SDL_HINT_JOYSTICK_HIDAPI_STEAM: *u8 = "SDL_JOYSTICK_HIDAPI_STEAM";
pub const SDL_HINT_JOYSTICK_HIDAPI_STEAM_HOME_LED: *u8 = "SDL_JOYSTICK_HIDAPI_STEAM_HOME_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_STEAMDECK: *u8 = "SDL_JOYSTICK_HIDAPI_STEAMDECK";
pub const SDL_HINT_JOYSTICK_HIDAPI_STEAM_HORI: *u8 = "SDL_JOYSTICK_HIDAPI_STEAM_HORI";
pub const SDL_HINT_JOYSTICK_HIDAPI_LG4FF: *u8 = "SDL_JOYSTICK_HIDAPI_LG4FF";
pub const SDL_HINT_JOYSTICK_HIDAPI_8BITDO: *u8 = "SDL_JOYSTICK_HIDAPI_8BITDO";
pub const SDL_HINT_JOYSTICK_HIDAPI_SINPUT: *u8 = "SDL_JOYSTICK_HIDAPI_SINPUT";
pub const SDL_HINT_JOYSTICK_HIDAPI_ZUIKI: *u8 = "SDL_JOYSTICK_HIDAPI_ZUIKI";
pub const SDL_HINT_JOYSTICK_HIDAPI_FLYDIGI: *u8 = "SDL_JOYSTICK_HIDAPI_FLYDIGI";
pub const SDL_HINT_JOYSTICK_HIDAPI_GAMESIR: *u8 = "SDL_JOYSTICK_HIDAPI_GAMESIR";
pub const SDL_HINT_JOYSTICK_HIDAPI_SWITCH: *u8 = "SDL_JOYSTICK_HIDAPI_SWITCH";
pub const SDL_HINT_JOYSTICK_HIDAPI_SWITCH_HOME_LED: *u8 = "SDL_JOYSTICK_HIDAPI_SWITCH_HOME_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_SWITCH_PLAYER_LED: *u8 = "SDL_JOYSTICK_HIDAPI_SWITCH_PLAYER_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_SWITCH2: *u8 = "SDL_JOYSTICK_HIDAPI_SWITCH2";
pub const SDL_HINT_JOYSTICK_HIDAPI_VERTICAL_JOY_CONS: *u8 = "SDL_JOYSTICK_HIDAPI_VERTICAL_JOY_CONS";
pub const SDL_HINT_JOYSTICK_HIDAPI_WII: *u8 = "SDL_JOYSTICK_HIDAPI_WII";
pub const SDL_HINT_JOYSTICK_HIDAPI_WII_PLAYER_LED: *u8 = "SDL_JOYSTICK_HIDAPI_WII_PLAYER_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX_360: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX_360";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX_360_PLAYER_LED: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX_360_PLAYER_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX_360_WIRELESS: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX_360_WIRELESS";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX_ONE: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX_ONE";
pub const SDL_HINT_JOYSTICK_HIDAPI_XBOX_ONE_HOME_LED: *u8 = "SDL_JOYSTICK_HIDAPI_XBOX_ONE_HOME_LED";
pub const SDL_HINT_JOYSTICK_HIDAPI_GIP: *u8 = "SDL_JOYSTICK_HIDAPI_GIP";
pub const SDL_HINT_JOYSTICK_HIDAPI_GIP_RESET_FOR_METADATA: *u8 = "SDL_JOYSTICK_HIDAPI_GIP_RESET_FOR_METADATA";
pub const SDL_HINT_JOYSTICK_IOKIT: *u8 = "SDL_JOYSTICK_IOKIT";
pub const SDL_HINT_JOYSTICK_LINUX_CLASSIC: *u8 = "SDL_JOYSTICK_LINUX_CLASSIC";
pub const SDL_HINT_JOYSTICK_LINUX_DEADZONES: *u8 = "SDL_JOYSTICK_LINUX_DEADZONES";
pub const SDL_HINT_JOYSTICK_LINUX_DIGITAL_HATS: *u8 = "SDL_JOYSTICK_LINUX_DIGITAL_HATS";
pub const SDL_HINT_JOYSTICK_LINUX_HAT_DEADZONES: *u8 = "SDL_JOYSTICK_LINUX_HAT_DEADZONES";
pub const SDL_HINT_JOYSTICK_MFI: *u8 = "SDL_JOYSTICK_MFI";
pub const SDL_HINT_JOYSTICK_RAWINPUT: *u8 = "SDL_JOYSTICK_RAWINPUT";
pub const SDL_HINT_JOYSTICK_RAWINPUT_CORRELATE_XINPUT: *u8 = "SDL_JOYSTICK_RAWINPUT_CORRELATE_XINPUT";
pub const SDL_HINT_JOYSTICK_ROG_CHAKRAM: *u8 = "SDL_JOYSTICK_ROG_CHAKRAM";
pub const SDL_HINT_JOYSTICK_THREAD: *u8 = "SDL_JOYSTICK_THREAD";
pub const SDL_HINT_JOYSTICK_THROTTLE_DEVICES: *u8 = "SDL_JOYSTICK_THROTTLE_DEVICES";
pub const SDL_HINT_JOYSTICK_THROTTLE_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_THROTTLE_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_WGI: *u8 = "SDL_JOYSTICK_WGI";
pub const SDL_HINT_JOYSTICK_WHEEL_DEVICES: *u8 = "SDL_JOYSTICK_WHEEL_DEVICES";
pub const SDL_HINT_JOYSTICK_WHEEL_DEVICES_EXCLUDED: *u8 = "SDL_JOYSTICK_WHEEL_DEVICES_EXCLUDED";
pub const SDL_HINT_JOYSTICK_ZERO_CENTERED_DEVICES: *u8 = "SDL_JOYSTICK_ZERO_CENTERED_DEVICES";
pub const SDL_HINT_JOYSTICK_HAPTIC_AXES: *u8 = "SDL_JOYSTICK_HAPTIC_AXES";
pub const SDL_HINT_KEYCODE_OPTIONS: *u8 = "SDL_KEYCODE_OPTIONS";
pub const SDL_HINT_KMSDRM_DEVICE_INDEX: *u8 = "SDL_KMSDRM_DEVICE_INDEX";
pub const SDL_HINT_KMSDRM_REQUIRE_DRM_MASTER: *u8 = "SDL_KMSDRM_REQUIRE_DRM_MASTER";
pub const SDL_HINT_KMSDRM_ATOMIC: *u8 = "SDL_KMSDRM_ATOMIC";
pub const SDL_HINT_LOGGING: *u8 = "SDL_LOGGING";
pub const SDL_HINT_MAC_BACKGROUND_APP: *u8 = "SDL_MAC_BACKGROUND_APP";
pub const SDL_HINT_MAC_CTRL_CLICK_EMULATE_RIGHT_CLICK: *u8 = "SDL_MAC_CTRL_CLICK_EMULATE_RIGHT_CLICK";
pub const SDL_HINT_MAC_OPENGL_ASYNC_DISPATCH: *u8 = "SDL_MAC_OPENGL_ASYNC_DISPATCH";
pub const SDL_HINT_MAC_OPTION_AS_ALT: *u8 = "SDL_MAC_OPTION_AS_ALT";
pub const SDL_HINT_MAC_SCROLL_MOMENTUM: *u8 = "SDL_MAC_SCROLL_MOMENTUM";
pub const SDL_HINT_MAC_USE_GCMOUSE: *u8 = "SDL_MAC_USE_GCMOUSE";
pub const SDL_HINT_MAC_PRESS_AND_HOLD: *u8 = "SDL_MAC_PRESS_AND_HOLD";
pub const SDL_HINT_MAIN_CALLBACK_RATE: *u8 = "SDL_MAIN_CALLBACK_RATE";
pub const SDL_HINT_MOUSE_AUTO_CAPTURE: *u8 = "SDL_MOUSE_AUTO_CAPTURE";
pub const SDL_HINT_MOUSE_DOUBLE_CLICK_RADIUS: *u8 = "SDL_MOUSE_DOUBLE_CLICK_RADIUS";
pub const SDL_HINT_MOUSE_DOUBLE_CLICK_TIME: *u8 = "SDL_MOUSE_DOUBLE_CLICK_TIME";
pub const SDL_HINT_MOUSE_DEFAULT_SYSTEM_CURSOR: *u8 = "SDL_MOUSE_DEFAULT_SYSTEM_CURSOR";
pub const SDL_HINT_MOUSE_DPI_SCALE_CURSORS: *u8 = "SDL_MOUSE_DPI_SCALE_CURSORS";
pub const SDL_HINT_MOUSE_EMULATE_WARP_WITH_RELATIVE: *u8 = "SDL_MOUSE_EMULATE_WARP_WITH_RELATIVE";
pub const SDL_HINT_MOUSE_FOCUS_CLICKTHROUGH: *u8 = "SDL_MOUSE_FOCUS_CLICKTHROUGH";
pub const SDL_HINT_MOUSE_NORMAL_SPEED_SCALE: *u8 = "SDL_MOUSE_NORMAL_SPEED_SCALE";
pub const SDL_HINT_MOUSE_RELATIVE_MODE_CENTER: *u8 = "SDL_MOUSE_RELATIVE_MODE_CENTER";
pub const SDL_HINT_MOUSE_RELATIVE_SPEED_SCALE: *u8 = "SDL_MOUSE_RELATIVE_SPEED_SCALE";
pub const SDL_HINT_MOUSE_RELATIVE_SYSTEM_SCALE: *u8 = "SDL_MOUSE_RELATIVE_SYSTEM_SCALE";
pub const SDL_HINT_MOUSE_RELATIVE_WARP_MOTION: *u8 = "SDL_MOUSE_RELATIVE_WARP_MOTION";
pub const SDL_HINT_MOUSE_RELATIVE_CURSOR_VISIBLE: *u8 = "SDL_MOUSE_RELATIVE_CURSOR_VISIBLE";
pub const SDL_HINT_MOUSE_TOUCH_EVENTS: *u8 = "SDL_MOUSE_TOUCH_EVENTS";
pub const SDL_HINT_MUTE_CONSOLE_KEYBOARD: *u8 = "SDL_MUTE_CONSOLE_KEYBOARD";
pub const SDL_HINT_NO_SIGNAL_HANDLERS: *u8 = "SDL_NO_SIGNAL_HANDLERS";
pub const SDL_HINT_OPENGL_LIBRARY: *u8 = "SDL_OPENGL_LIBRARY";
pub const SDL_HINT_EGL_LIBRARY: *u8 = "SDL_EGL_LIBRARY";
pub const SDL_HINT_OPENGL_ES_DRIVER: *u8 = "SDL_OPENGL_ES_DRIVER";
pub const SDL_HINT_OPENGL_FORCE_SRGB_FRAMEBUFFER: *u8 = "SDL_OPENGL_FORCE_SRGB_FRAMEBUFFER";
pub const SDL_HINT_OPENVR_LIBRARY: *u8 = "SDL_OPENVR_LIBRARY";
pub const SDL_HINT_ORIENTATIONS: *u8 = "SDL_ORIENTATIONS";
pub const SDL_HINT_POLL_SENTINEL: *u8 = "SDL_POLL_SENTINEL";
pub const SDL_HINT_PREFERRED_LOCALES: *u8 = "SDL_PREFERRED_LOCALES";
pub const SDL_HINT_QUIT_ON_LAST_WINDOW_CLOSE: *u8 = "SDL_QUIT_ON_LAST_WINDOW_CLOSE";
pub const SDL_HINT_RENDER_DIRECT3D_THREADSAFE: *u8 = "SDL_RENDER_DIRECT3D_THREADSAFE";
pub const SDL_HINT_RENDER_DIRECT3D11_DEBUG: *u8 = "SDL_RENDER_DIRECT3D11_DEBUG";
pub const SDL_HINT_RENDER_DIRECT3D11_WARP: *u8 = "SDL_RENDER_DIRECT3D11_WARP";
pub const SDL_HINT_RENDER_VULKAN_DEBUG: *u8 = "SDL_RENDER_VULKAN_DEBUG";
pub const SDL_HINT_RENDER_GPU_DEBUG: *u8 = "SDL_RENDER_GPU_DEBUG";
pub const SDL_HINT_RENDER_GPU_LOW_POWER: *u8 = "SDL_RENDER_GPU_LOW_POWER";
pub const SDL_HINT_RENDER_DRIVER: *u8 = "SDL_RENDER_DRIVER";
pub const SDL_HINT_RENDER_LINE_METHOD: *u8 = "SDL_RENDER_LINE_METHOD";
pub const SDL_HINT_RENDER_METAL_PREFER_LOW_POWER_DEVICE: *u8 = "SDL_RENDER_METAL_PREFER_LOW_POWER_DEVICE";
pub const SDL_HINT_RENDER_VSYNC: *u8 = "SDL_RENDER_VSYNC";
pub const SDL_HINT_RETURN_KEY_HIDES_IME: *u8 = "SDL_RETURN_KEY_HIDES_IME";
pub const SDL_HINT_ROG_GAMEPAD_MICE: *u8 = "SDL_ROG_GAMEPAD_MICE";
pub const SDL_HINT_ROG_GAMEPAD_MICE_EXCLUDED: *u8 = "SDL_ROG_GAMEPAD_MICE_EXCLUDED";
pub const SDL_HINT_PS2_GS_WIDTH: *u8 = "SDL_PS2_GS_WIDTH";
pub const SDL_HINT_PS2_GS_HEIGHT: *u8 = "SDL_PS2_GS_HEIGHT";
pub const SDL_HINT_PS2_GS_PROGRESSIVE: *u8 = "SDL_PS2_GS_PROGRESSIVE";
pub const SDL_HINT_PS2_GS_MODE: *u8 = "SDL_PS2_GS_MODE";
pub const SDL_HINT_RPI_VIDEO_LAYER: *u8 = "SDL_RPI_VIDEO_LAYER";
pub const SDL_HINT_SCREENSAVER_INHIBIT_ACTIVITY_NAME: *u8 = "SDL_SCREENSAVER_INHIBIT_ACTIVITY_NAME";
pub const SDL_HINT_SHUTDOWN_DBUS_ON_QUIT: *u8 = "SDL_SHUTDOWN_DBUS_ON_QUIT";
pub const SDL_HINT_STORAGE_TITLE_DRIVER: *u8 = "SDL_STORAGE_TITLE_DRIVER";
pub const SDL_HINT_STORAGE_USER_DRIVER: *u8 = "SDL_STORAGE_USER_DRIVER";
pub const SDL_HINT_THREAD_FORCE_REALTIME_TIME_CRITICAL: *u8 = "SDL_THREAD_FORCE_REALTIME_TIME_CRITICAL";
pub const SDL_HINT_THREAD_PRIORITY_POLICY: *u8 = "SDL_THREAD_PRIORITY_POLICY";
pub const SDL_HINT_TIMER_RESOLUTION: *u8 = "SDL_TIMER_RESOLUTION";
pub const SDL_HINT_TOUCH_MOUSE_EVENTS: *u8 = "SDL_TOUCH_MOUSE_EVENTS";
pub const SDL_HINT_TRACKPAD_IS_TOUCH_ONLY: *u8 = "SDL_TRACKPAD_IS_TOUCH_ONLY";
pub const SDL_HINT_TV_REMOTE_AS_JOYSTICK: *u8 = "SDL_TV_REMOTE_AS_JOYSTICK";
pub const SDL_HINT_VIDEO_ALLOW_SCREENSAVER: *u8 = "SDL_VIDEO_ALLOW_SCREENSAVER";
pub const SDL_HINT_VIDEO_DISPLAY_PRIORITY: *u8 = "SDL_VIDEO_DISPLAY_PRIORITY";
pub const SDL_HINT_VIDEO_DOUBLE_BUFFER: *u8 = "SDL_VIDEO_DOUBLE_BUFFER";
pub const SDL_HINT_VIDEO_DRIVER: *u8 = "SDL_VIDEO_DRIVER";
pub const SDL_HINT_VIDEO_DUMMY_SAVE_FRAMES: *u8 = "SDL_VIDEO_DUMMY_SAVE_FRAMES";
pub const SDL_HINT_VIDEO_EGL_ALLOW_GETDISPLAY_FALLBACK: *u8 = "SDL_VIDEO_EGL_ALLOW_GETDISPLAY_FALLBACK";
pub const SDL_HINT_VIDEO_FORCE_EGL: *u8 = "SDL_VIDEO_FORCE_EGL";
pub const SDL_HINT_VIDEO_MAC_FULLSCREEN_SPACES: *u8 = "SDL_VIDEO_MAC_FULLSCREEN_SPACES";
pub const SDL_HINT_VIDEO_MAC_FULLSCREEN_MENU_VISIBILITY: *u8 = "SDL_VIDEO_MAC_FULLSCREEN_MENU_VISIBILITY";
pub const SDL_HINT_VIDEO_METAL_AUTO_RESIZE_DRAWABLE: *u8 = "SDL_VIDEO_METAL_AUTO_RESIZE_DRAWABLE";
pub const SDL_HINT_VIDEO_MATCH_EXCLUSIVE_MODE_ON_MOVE: *u8 = "SDL_VIDEO_MATCH_EXCLUSIVE_MODE_ON_MOVE";
pub const SDL_HINT_VIDEO_MINIMIZE_ON_FOCUS_LOSS: *u8 = "SDL_VIDEO_MINIMIZE_ON_FOCUS_LOSS";
pub const SDL_HINT_VIDEO_OFFSCREEN_SAVE_FRAMES: *u8 = "SDL_VIDEO_OFFSCREEN_SAVE_FRAMES";
pub const SDL_HINT_VIDEO_SYNC_WINDOW_OPERATIONS: *u8 = "SDL_VIDEO_SYNC_WINDOW_OPERATIONS";
pub const SDL_HINT_VIDEO_WAYLAND_ALLOW_LIBDECOR: *u8 = "SDL_VIDEO_WAYLAND_ALLOW_LIBDECOR";
pub const SDL_HINT_VIDEO_WAYLAND_MODE_EMULATION: *u8 = "SDL_VIDEO_WAYLAND_MODE_EMULATION";
pub const SDL_HINT_VIDEO_WAYLAND_MODE_SCALING: *u8 = "SDL_VIDEO_WAYLAND_MODE_SCALING";
pub const SDL_HINT_VIDEO_WAYLAND_PREFER_LIBDECOR: *u8 = "SDL_VIDEO_WAYLAND_PREFER_LIBDECOR";
pub const SDL_HINT_VIDEO_WAYLAND_SCALE_TO_DISPLAY: *u8 = "SDL_VIDEO_WAYLAND_SCALE_TO_DISPLAY";
pub const SDL_HINT_VIDEO_WIN_D3DCOMPILER: *u8 = "SDL_VIDEO_WIN_D3DCOMPILER";
pub const SDL_HINT_VIDEO_X11_ENABLE_XSYNC_EXT: *u8 = "SDL_VIDEO_X11_ENABLE_XSYNC_EXT";
pub const SDL_HINT_VIDEO_X11_EXTERNAL_WINDOW_INPUT: *u8 = "SDL_VIDEO_X11_EXTERNAL_WINDOW_INPUT";
pub const SDL_HINT_VIDEO_X11_NET_WM_BYPASS_COMPOSITOR: *u8 = "SDL_VIDEO_X11_NET_WM_BYPASS_COMPOSITOR";
pub const SDL_HINT_VIDEO_X11_NET_WM_PING: *u8 = "SDL_VIDEO_X11_NET_WM_PING";
pub const SDL_HINT_VIDEO_X11_NODIRECTCOLOR: *u8 = "SDL_VIDEO_X11_NODIRECTCOLOR";
pub const SDL_HINT_VIDEO_X11_SCALING_FACTOR: *u8 = "SDL_VIDEO_X11_SCALING_FACTOR";
pub const SDL_HINT_VIDEO_X11_VISUALID: *u8 = "SDL_VIDEO_X11_VISUALID";
pub const SDL_HINT_VIDEO_X11_WINDOW_VISUALID: *u8 = "SDL_VIDEO_X11_WINDOW_VISUALID";
pub const SDL_HINT_VIDEO_X11_XRANDR: *u8 = "SDL_VIDEO_X11_XRANDR";
pub const SDL_HINT_VISIONOS_HDR_HEADROOM_UI: *u8 = "SDL_VISIONOS_HDR_HEADROOM_UI";
pub const SDL_HINT_VITA_ENABLE_BACK_TOUCH: *u8 = "SDL_VITA_ENABLE_BACK_TOUCH";
pub const SDL_HINT_VITA_ENABLE_FRONT_TOUCH: *u8 = "SDL_VITA_ENABLE_FRONT_TOUCH";
pub const SDL_HINT_VITA_MODULE_PATH: *u8 = "SDL_VITA_MODULE_PATH";
pub const SDL_HINT_VITA_PVR_INIT: *u8 = "SDL_VITA_PVR_INIT";
pub const SDL_HINT_VITA_RESOLUTION: *u8 = "SDL_VITA_RESOLUTION";
pub const SDL_HINT_VITA_PVR_OPENGL: *u8 = "SDL_VITA_PVR_OPENGL";
pub const SDL_HINT_VITA_TOUCH_MOUSE_DEVICE: *u8 = "SDL_VITA_TOUCH_MOUSE_DEVICE";
pub const SDL_HINT_VULKAN_DISPLAY: *u8 = "SDL_VULKAN_DISPLAY";
pub const SDL_HINT_VULKAN_LIBRARY: *u8 = "SDL_VULKAN_LIBRARY";
pub const SDL_HINT_WAVE_FACT_CHUNK: *u8 = "SDL_WAVE_FACT_CHUNK";
pub const SDL_HINT_WAVE_CHUNK_LIMIT: *u8 = "SDL_WAVE_CHUNK_LIMIT";
pub const SDL_HINT_WAVE_RIFF_CHUNK_SIZE: *u8 = "SDL_WAVE_RIFF_CHUNK_SIZE";
pub const SDL_HINT_WAVE_TRUNCATION: *u8 = "SDL_WAVE_TRUNCATION";
pub const SDL_HINT_WINDOW_ACTIVATE_WHEN_RAISED: *u8 = "SDL_WINDOW_ACTIVATE_WHEN_RAISED";
pub const SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN: *u8 = "SDL_WINDOW_ACTIVATE_WHEN_SHOWN";
pub const SDL_HINT_WINDOW_ALLOW_TOPMOST: *u8 = "SDL_WINDOW_ALLOW_TOPMOST";
pub const SDL_HINT_WINDOW_FRAME_USABLE_WHILE_CURSOR_HIDDEN: *u8 = "SDL_WINDOW_FRAME_USABLE_WHILE_CURSOR_HIDDEN";
pub const SDL_HINT_WINDOWS_CLOSE_ON_ALT_F4: *u8 = "SDL_WINDOWS_CLOSE_ON_ALT_F4";
pub const SDL_HINT_WINDOWS_ENABLE_MENU_MNEMONICS: *u8 = "SDL_WINDOWS_ENABLE_MENU_MNEMONICS";
pub const SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP: *u8 = "SDL_WINDOWS_ENABLE_MESSAGELOOP";
pub const SDL_HINT_WINDOWS_GAMEINPUT: *u8 = "SDL_WINDOWS_GAMEINPUT";
pub const SDL_HINT_WINDOWS_RAW_KEYBOARD: *u8 = "SDL_WINDOWS_RAW_KEYBOARD";
pub const SDL_HINT_WINDOWS_RAW_KEYBOARD_EXCLUDE_HOTKEYS: *u8 = "SDL_WINDOWS_RAW_KEYBOARD_EXCLUDE_HOTKEYS";
pub const SDL_HINT_WINDOWS_RAW_KEYBOARD_INPUTSINK: *u8 = "SDL_WINDOWS_RAW_KEYBOARD_INPUTSINK";
pub const SDL_HINT_WINDOWS_RAW_MOUSE_NOLEGACY: *u8 = "SDL_WINDOWS_RAW_MOUSE_NOLEGACY";
pub const SDL_HINT_WINDOWS_FORCE_SEMAPHORE_KERNEL: *u8 = "SDL_WINDOWS_FORCE_SEMAPHORE_KERNEL";
pub const SDL_HINT_WINDOWS_INTRESOURCE_ICON: *u8 = "SDL_WINDOWS_INTRESOURCE_ICON";
pub const SDL_HINT_WINDOWS_INTRESOURCE_ICON_SMALL: *u8 = "SDL_WINDOWS_INTRESOURCE_ICON_SMALL";
pub const SDL_HINT_WINDOWS_USE_D3D9EX: *u8 = "SDL_WINDOWS_USE_D3D9EX";
pub const SDL_HINT_WINDOWS_ERASE_BACKGROUND_MODE: *u8 = "SDL_WINDOWS_ERASE_BACKGROUND_MODE";
pub const SDL_HINT_X11_FORCE_OVERRIDE_REDIRECT: *u8 = "SDL_X11_FORCE_OVERRIDE_REDIRECT";
pub const SDL_HINT_X11_WINDOW_TYPE: *u8 = "SDL_X11_WINDOW_TYPE";
pub const SDL_HINT_X11_XCB_LIBRARY: *u8 = "SDL_X11_XCB_LIBRARY";
pub const SDL_HINT_XINPUT_ENABLED: *u8 = "SDL_XINPUT_ENABLED";
pub const SDL_HINT_ASSERT: *u8 = "SDL_ASSERT";
pub const SDL_HINT_PEN_MOUSE_EVENTS: *u8 = "SDL_PEN_MOUSE_EVENTS";
pub const SDL_HINT_PEN_TOUCH_EVENTS: *u8 = "SDL_PEN_TOUCH_EVENTS";

pub const SDL_HintPriority := enum open u32 {
    SDL_HINT_DEFAULT = 0;
    SDL_HINT_NORMAL = 1;
    SDL_HINT_OVERRIDE = 2;
};

@c_import(.{ library = "sdl" })
pub const SDL_SetHintWithPriority: fn(name: ?*u8, value: ?*u8, priority: SDL_HintPriority) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetHint: fn(name: ?*u8, value: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResetHint: fn(name: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ResetHints: fn();

@c_import(.{ library = "sdl" })
pub const SDL_GetHint: fn(name: ?*u8) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetHintBoolean: fn(name: ?*u8, default_value: b8) -> b8;

pub const SDL_HintCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8, argument_3: ?*u8));

@c_import(.{ library = "sdl" })
pub const SDL_AddHintCallback: fn(name: ?*u8, callback: SDL_HintCallback, userdata: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveHintCallback: fn(name: ?*u8, callback: SDL_HintCallback, userdata: ?*mut u8);

pub const SDL_InitFlags := Uint32;
pub const SDL_INIT_AUDIO: c_uint = 16;
pub const SDL_INIT_VIDEO: c_uint = 32;
pub const SDL_INIT_JOYSTICK: c_uint = 512;
pub const SDL_INIT_HAPTIC: c_uint = 4096;
pub const SDL_INIT_GAMEPAD: c_uint = 8192;
pub const SDL_INIT_EVENTS: c_uint = 16384;
pub const SDL_INIT_SENSOR: c_uint = 32768;
pub const SDL_INIT_CAMERA: c_uint = 65536;

pub const SDL_AppResult := enum open u32 {
    SDL_APP_CONTINUE = 0;
    SDL_APP_SUCCESS = 1;
    SDL_APP_FAILURE = 2;
};

pub const SDL_AppInit_func := ?c_fn(
    fn(argument_0: ?*mut ?*mut u8, argument_1: c_int, argument_2: ?*mut ?*mut u8) -> SDL_AppResult,
);
pub const SDL_AppIterate_func := ?c_fn(fn(argument_0: ?*mut u8) -> SDL_AppResult);
pub const SDL_AppEvent_func := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_Event) -> SDL_AppResult);
pub const SDL_AppQuit_func := ?c_fn(fn(argument_0: ?*mut u8, argument_1: SDL_AppResult));

@c_import(.{ library = "sdl" })
pub const SDL_Init: fn(flags: SDL_InitFlags) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_InitSubSystem: fn(flags: SDL_InitFlags) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_QuitSubSystem: fn(flags: SDL_InitFlags);

@c_import(.{ library = "sdl" })
pub const SDL_WasInit: fn(flags: SDL_InitFlags) -> SDL_InitFlags;

@c_import(.{ library = "sdl" })
pub const SDL_Quit: fn();

@c_import(.{ library = "sdl" })
pub const SDL_IsMainThread: fn() -> b8;

pub const SDL_MainThreadCallback := ?c_fn(fn(argument_0: ?*mut u8));

@c_import(.{ library = "sdl" })
pub const SDL_RunOnMainThread: fn(callback: SDL_MainThreadCallback, userdata: ?*mut u8, wait_complete: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAppMetadata: fn(appname: ?*u8, appversion: ?*u8, appidentifier: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetAppMetadataProperty: fn(name: ?*u8, value: ?*u8) -> b8;

pub const SDL_PROP_APP_METADATA_NAME_STRING: *u8 = "SDL.app.metadata.name";
pub const SDL_PROP_APP_METADATA_VERSION_STRING: *u8 = "SDL.app.metadata.version";
pub const SDL_PROP_APP_METADATA_IDENTIFIER_STRING: *u8 = "SDL.app.metadata.identifier";
pub const SDL_PROP_APP_METADATA_CREATOR_STRING: *u8 = "SDL.app.metadata.creator";
pub const SDL_PROP_APP_METADATA_COPYRIGHT_STRING: *u8 = "SDL.app.metadata.copyright";
pub const SDL_PROP_APP_METADATA_URL_STRING: *u8 = "SDL.app.metadata.url";
pub const SDL_PROP_APP_METADATA_TYPE_STRING: *u8 = "SDL.app.metadata.type";

@c_import(.{ library = "sdl" })
pub const SDL_GetAppMetadataProperty: fn(name: ?*u8) -> ?*u8;

@opaque
pub const SDL_SharedObject := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_LoadObject: fn(sofile: ?*u8) -> ?*mut SDL_SharedObject;

@c_import(.{ library = "sdl" })
pub const SDL_LoadFunction: fn(handle: ?*mut SDL_SharedObject, name: ?*u8) -> SDL_FunctionPointer;

@c_import(.{ library = "sdl" })
pub const SDL_UnloadObject: fn(handle: ?*mut SDL_SharedObject);

@c_layout
pub const SDL_Locale := struct {
    language: ?*u8 = .none;
    country: ?*u8 = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetPreferredLocales: fn(count: ?*mut c_int) -> ?*mut ?*mut SDL_Locale;

pub const SDL_LogCategory := enum open u32 {
    SDL_LOG_CATEGORY_APPLICATION = 0;
    SDL_LOG_CATEGORY_ERROR = 1;
    SDL_LOG_CATEGORY_ASSERT = 2;
    SDL_LOG_CATEGORY_SYSTEM = 3;
    SDL_LOG_CATEGORY_AUDIO = 4;
    SDL_LOG_CATEGORY_VIDEO = 5;
    SDL_LOG_CATEGORY_RENDER = 6;
    SDL_LOG_CATEGORY_INPUT = 7;
    SDL_LOG_CATEGORY_TEST = 8;
    SDL_LOG_CATEGORY_GPU = 9;
    SDL_LOG_CATEGORY_RESERVED2 = 10;
    SDL_LOG_CATEGORY_RESERVED3 = 11;
    SDL_LOG_CATEGORY_RESERVED4 = 12;
    SDL_LOG_CATEGORY_RESERVED5 = 13;
    SDL_LOG_CATEGORY_RESERVED6 = 14;
    SDL_LOG_CATEGORY_RESERVED7 = 15;
    SDL_LOG_CATEGORY_RESERVED8 = 16;
    SDL_LOG_CATEGORY_RESERVED9 = 17;
    SDL_LOG_CATEGORY_RESERVED10 = 18;
    SDL_LOG_CATEGORY_CUSTOM = 19;
};

pub const SDL_LogPriority := enum open u32 {
    SDL_LOG_PRIORITY_INVALID = 0;
    SDL_LOG_PRIORITY_TRACE = 1;
    SDL_LOG_PRIORITY_VERBOSE = 2;
    SDL_LOG_PRIORITY_DEBUG = 3;
    SDL_LOG_PRIORITY_INFO = 4;
    SDL_LOG_PRIORITY_WARN = 5;
    SDL_LOG_PRIORITY_ERROR = 6;
    SDL_LOG_PRIORITY_CRITICAL = 7;
    SDL_LOG_PRIORITY_COUNT = 8;
};

@c_import(.{ library = "sdl" })
pub const SDL_SetLogPriorities: fn(priority: SDL_LogPriority);

@c_import(.{ library = "sdl" })
pub const SDL_SetLogPriority: fn(category: c_int, priority: SDL_LogPriority);

@c_import(.{ library = "sdl" })
pub const SDL_GetLogPriority: fn(category: c_int) -> SDL_LogPriority;

@c_import(.{ library = "sdl" })
pub const SDL_ResetLogPriorities: fn();

@c_import(.{ library = "sdl" })
pub const SDL_SetLogPriorityPrefix: fn(priority: SDL_LogPriority, prefix: ?*u8) -> b8;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_Log: fn(fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogTrace: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogVerbose: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogDebug: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogInfo: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogWarn: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogError: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogCritical: fn(category: c_int, fmt: ?*u8);

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_LogMessage: fn(category: c_int, priority: SDL_LogPriority, fmt: ?*u8);

pub const SDL_LogOutputFunction := ?c_fn(
    fn(argument_0: ?*mut u8, argument_1: c_int, argument_2: SDL_LogPriority, argument_3: ?*u8),
);

@c_import(.{ library = "sdl" })
pub const SDL_GetDefaultLogOutputFunction: fn() -> SDL_LogOutputFunction;

@c_import(.{ library = "sdl" })
pub const SDL_GetLogOutputFunction: fn(callback: ?*mut SDL_LogOutputFunction, userdata: ?*mut ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_SetLogOutputFunction: fn(callback: SDL_LogOutputFunction, userdata: ?*mut u8);

pub const SDL_MessageBoxFlags := Uint32;
pub const SDL_MESSAGEBOX_ERROR: c_uint = 16;
pub const SDL_MESSAGEBOX_WARNING: c_uint = 32;
pub const SDL_MESSAGEBOX_INFORMATION: c_uint = 64;
pub const SDL_MESSAGEBOX_BUTTONS_LEFT_TO_RIGHT: c_uint = 128;
pub const SDL_MESSAGEBOX_BUTTONS_RIGHT_TO_LEFT: c_uint = 256;
pub const SDL_MessageBoxButtonFlags := Uint32;
pub const SDL_MESSAGEBOX_BUTTON_RETURNKEY_DEFAULT: c_uint = 1;
pub const SDL_MESSAGEBOX_BUTTON_ESCAPEKEY_DEFAULT: c_uint = 2;

@c_layout
pub const SDL_MessageBoxButtonData := struct {
    flags: SDL_MessageBoxButtonFlags = 0;
    buttonID: c_int = 0;
    text: ?*u8 = .none;
};

@c_layout
pub const SDL_MessageBoxColor := struct {
    r: Uint8 = 0;
    g: Uint8 = 0;
    b: Uint8 = 0;
};

pub const SDL_MessageBoxColorType := enum open u32 {
    SDL_MESSAGEBOX_COLOR_BACKGROUND = 0;
    SDL_MESSAGEBOX_COLOR_TEXT = 1;
    SDL_MESSAGEBOX_COLOR_BUTTON_BORDER = 2;
    SDL_MESSAGEBOX_COLOR_BUTTON_BACKGROUND = 3;
    SDL_MESSAGEBOX_COLOR_BUTTON_SELECTED = 4;
    SDL_MESSAGEBOX_COLOR_COUNT = 5;
};

@c_layout
pub const SDL_MessageBoxColorScheme := struct {
    colors: SDL_MessageBoxColor[5] = .{};
};

@c_layout
pub const SDL_MessageBoxData := struct {
    flags: SDL_MessageBoxFlags = 0;
    window: ?*mut SDL_Window = .none;
    title: ?*u8 = .none;
    message: ?*u8 = .none;
    numbuttons: c_int = 0;
    buttons: ?*SDL_MessageBoxButtonData = .none;
    colorScheme: ?*SDL_MessageBoxColorScheme = .none;
};

@c_import(.{ library = "sdl" })
pub const SDL_ShowMessageBox: fn(messageboxdata: ?*SDL_MessageBoxData, buttonid: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ShowSimpleMessageBox: fn(
    flags: SDL_MessageBoxFlags,
    title: ?*u8,
    message: ?*u8,
    window: ?*mut SDL_Window,
) -> b8;

pub const SDL_MetalView := ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_Metal_CreateView: fn(window: ?*mut SDL_Window) -> SDL_MetalView;

@c_import(.{ library = "sdl" })
pub const SDL_Metal_DestroyView: fn(view: SDL_MetalView);

@c_import(.{ library = "sdl" })
pub const SDL_Metal_GetLayer: fn(view: SDL_MetalView) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_OpenURL: fn(url: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetPlatform: fn() -> ?*u8;

@opaque
pub const SDL_Process := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateProcess: fn(args: ?*?*u8, pipe_stdio: b8) -> ?*mut SDL_Process;

pub const SDL_ProcessIO := enum open u32 {
    SDL_PROCESS_STDIO_INHERITED = 0;
    SDL_PROCESS_STDIO_NULL = 1;
    SDL_PROCESS_STDIO_APP = 2;
    SDL_PROCESS_STDIO_REDIRECT = 3;
};

@c_import(.{ library = "sdl" })
pub const SDL_CreateProcessWithProperties: fn(props: SDL_PropertiesID) -> ?*mut SDL_Process;

pub const SDL_PROP_PROCESS_CREATE_ARGS_POINTER: *u8 = "SDL.process.create.args";
pub const SDL_PROP_PROCESS_CREATE_ENVIRONMENT_POINTER: *u8 = "SDL.process.create.environment";
pub const SDL_PROP_PROCESS_CREATE_WORKING_DIRECTORY_STRING: *u8 = "SDL.process.create.working_directory";
pub const SDL_PROP_PROCESS_CREATE_STDIN_NUMBER: *u8 = "SDL.process.create.stdin_option";
pub const SDL_PROP_PROCESS_CREATE_STDIN_POINTER: *u8 = "SDL.process.create.stdin_source";
pub const SDL_PROP_PROCESS_CREATE_STDOUT_NUMBER: *u8 = "SDL.process.create.stdout_option";
pub const SDL_PROP_PROCESS_CREATE_STDOUT_POINTER: *u8 = "SDL.process.create.stdout_source";
pub const SDL_PROP_PROCESS_CREATE_STDERR_NUMBER: *u8 = "SDL.process.create.stderr_option";
pub const SDL_PROP_PROCESS_CREATE_STDERR_POINTER: *u8 = "SDL.process.create.stderr_source";
pub const SDL_PROP_PROCESS_CREATE_STDERR_TO_STDOUT_BOOLEAN: *u8 = "SDL.process.create.stderr_to_stdout";
pub const SDL_PROP_PROCESS_CREATE_BACKGROUND_BOOLEAN: *u8 = "SDL.process.create.background";
pub const SDL_PROP_PROCESS_CREATE_CMDLINE_STRING: *u8 = "SDL.process.create.cmdline";

@c_import(.{ library = "sdl" })
pub const SDL_GetProcessProperties: fn(process: ?*mut SDL_Process) -> SDL_PropertiesID;

pub const SDL_PROP_PROCESS_PID_NUMBER: *u8 = "SDL.process.pid";
pub const SDL_PROP_PROCESS_STDIN_POINTER: *u8 = "SDL.process.stdin";
pub const SDL_PROP_PROCESS_STDOUT_POINTER: *u8 = "SDL.process.stdout";
pub const SDL_PROP_PROCESS_STDERR_POINTER: *u8 = "SDL.process.stderr";
pub const SDL_PROP_PROCESS_BACKGROUND_BOOLEAN: *u8 = "SDL.process.background";

@c_import(.{ library = "sdl" })
pub const SDL_ReadProcess: fn(process: ?*mut SDL_Process, datasize: ?*mut u64, exitcode: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetProcessInput: fn(process: ?*mut SDL_Process) -> ?*mut SDL_IOStream;

@c_import(.{ library = "sdl" })
pub const SDL_GetProcessOutput: fn(process: ?*mut SDL_Process) -> ?*mut SDL_IOStream;

@c_import(.{ library = "sdl" })
pub const SDL_KillProcess: fn(process: ?*mut SDL_Process, force: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WaitProcess: fn(process: ?*mut SDL_Process, block_: b8, exitcode: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyProcess: fn(process: ?*mut SDL_Process);

pub const SDL_SOFTWARE_RENDERER: *u8 = "software";
pub const SDL_GPU_RENDERER: *u8 = "gpu";

@c_layout
pub const SDL_Vertex := struct {
    position: SDL_FPoint = .{};
    color: SDL_FColor = .{};
    tex_coord: SDL_FPoint = .{};
};

pub const SDL_TextureAccess := enum open u32 {
    SDL_TEXTUREACCESS_STATIC = 0;
    SDL_TEXTUREACCESS_STREAMING = 1;
    SDL_TEXTUREACCESS_TARGET = 2;
};

pub const SDL_TextureAddressMode := enum open s32 {
    SDL_TEXTURE_ADDRESS_INVALID = -1;
    SDL_TEXTURE_ADDRESS_AUTO = 0;
    SDL_TEXTURE_ADDRESS_CLAMP = 1;
    SDL_TEXTURE_ADDRESS_WRAP = 2;
};

pub const SDL_RendererLogicalPresentation := enum open u32 {
    SDL_LOGICAL_PRESENTATION_DISABLED = 0;
    SDL_LOGICAL_PRESENTATION_STRETCH = 1;
    SDL_LOGICAL_PRESENTATION_LETTERBOX = 2;
    SDL_LOGICAL_PRESENTATION_OVERSCAN = 3;
    SDL_LOGICAL_PRESENTATION_INTEGER_SCALE = 4;
};

@opaque
pub const SDL_Renderer := struct {};

@c_layout
pub const SDL_Texture := struct {
    format: SDL_PixelFormat = .SDL_PIXELFORMAT_UNKNOWN;
    w: c_int = 0;
    h: c_int = 0;
    refcount: c_int = 0;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetNumRenderDrivers: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderDriver: fn(index: c_int) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateWindowAndRenderer: fn(
    title: ?*u8,
    width: c_int,
    height: c_int,
    window_flags: SDL_WindowFlags,
    window: ?*mut ?*mut SDL_Window,
    renderer: ?*mut ?*mut SDL_Renderer,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateRenderer: fn(window: ?*mut SDL_Window, name: ?*u8) -> ?*mut SDL_Renderer;

@c_import(.{ library = "sdl" })
pub const SDL_CreateRendererWithProperties: fn(props: SDL_PropertiesID) -> ?*mut SDL_Renderer;

pub const SDL_PROP_RENDERER_CREATE_NAME_STRING: *u8 = "SDL.renderer.create.name";
pub const SDL_PROP_RENDERER_CREATE_WINDOW_POINTER: *u8 = "SDL.renderer.create.window";
pub const SDL_PROP_RENDERER_CREATE_SURFACE_POINTER: *u8 = "SDL.renderer.create.surface";
pub const SDL_PROP_RENDERER_CREATE_OUTPUT_COLORSPACE_NUMBER: *u8 = "SDL.renderer.create.output_colorspace";
pub const SDL_PROP_RENDERER_CREATE_PRESENT_VSYNC_NUMBER: *u8 = "SDL.renderer.create.present_vsync";
pub const SDL_PROP_RENDERER_CREATE_GPU_DEVICE_POINTER: *u8 = "SDL.renderer.create.gpu.device";
pub const SDL_PROP_RENDERER_CREATE_GPU_SHADERS_SPIRV_BOOLEAN: *u8 = "SDL.renderer.create.gpu.shaders_spirv";
pub const SDL_PROP_RENDERER_CREATE_GPU_SHADERS_DXIL_BOOLEAN: *u8 = "SDL.renderer.create.gpu.shaders_dxil";
pub const SDL_PROP_RENDERER_CREATE_GPU_SHADERS_MSL_BOOLEAN: *u8 = "SDL.renderer.create.gpu.shaders_msl";
pub const SDL_PROP_RENDERER_CREATE_METAL_DEVICE_POINTER: *u8 = "SDL.renderer.create.metal.device";
pub const SDL_PROP_RENDERER_CREATE_METAL_COMMAND_QUEUE_POINTER: *u8 = "SDL.renderer.create.metal.command_queue";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_INSTANCE_POINTER: *u8 = "SDL.renderer.create.vulkan.instance";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_SURFACE_NUMBER: *u8 = "SDL.renderer.create.vulkan.surface";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_PHYSICAL_DEVICE_POINTER: *u8 = "SDL.renderer.create.vulkan.physical_device";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_DEVICE_POINTER: *u8 = "SDL.renderer.create.vulkan.device";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_GRAPHICS_QUEUE_FAMILY_INDEX_NUMBER: *u8 = "SDL.renderer.create.vulkan.graphics_queue_family_index";
pub const SDL_PROP_RENDERER_CREATE_VULKAN_PRESENT_QUEUE_FAMILY_INDEX_NUMBER: *u8 = "SDL.renderer.create.vulkan.present_queue_family_index";

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPURenderer: fn(device: ?*mut SDL_GPUDevice, window: ?*mut SDL_Window) -> ?*mut SDL_Renderer;

@c_import(.{ library = "sdl" })
pub const SDL_GetGPURendererDevice: fn(renderer: ?*mut SDL_Renderer) -> ?*mut SDL_GPUDevice;

@c_import(.{ library = "sdl" })
pub const SDL_CreateSoftwareRenderer: fn(surface: ?*mut SDL_Surface) -> ?*mut SDL_Renderer;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderer: fn(window: ?*mut SDL_Window) -> ?*mut SDL_Renderer;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderWindow: fn(renderer: ?*mut SDL_Renderer) -> ?*mut SDL_Window;

@c_import(.{ library = "sdl" })
pub const SDL_GetRendererName: fn(renderer: ?*mut SDL_Renderer) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRendererProperties: fn(renderer: ?*mut SDL_Renderer) -> SDL_PropertiesID;

pub const SDL_PROP_RENDERER_NAME_STRING: *u8 = "SDL.renderer.name";
pub const SDL_PROP_RENDERER_WINDOW_POINTER: *u8 = "SDL.renderer.window";
pub const SDL_PROP_RENDERER_SURFACE_POINTER: *u8 = "SDL.renderer.surface";
pub const SDL_PROP_RENDERER_VSYNC_NUMBER: *u8 = "SDL.renderer.vsync";
pub const SDL_PROP_RENDERER_MAX_TEXTURE_SIZE_NUMBER: *u8 = "SDL.renderer.max_texture_size";
pub const SDL_PROP_RENDERER_TEXTURE_FORMATS_POINTER: *u8 = "SDL.renderer.texture_formats";
pub const SDL_PROP_RENDERER_TEXTURE_WRAPPING_BOOLEAN: *u8 = "SDL.renderer.texture_wrapping";
pub const SDL_PROP_RENDERER_OUTPUT_COLORSPACE_NUMBER: *u8 = "SDL.renderer.output_colorspace";
pub const SDL_PROP_RENDERER_HDR_ENABLED_BOOLEAN: *u8 = "SDL.renderer.HDR_enabled";
pub const SDL_PROP_RENDERER_SDR_WHITE_POINT_FLOAT: *u8 = "SDL.renderer.SDR_white_point";
pub const SDL_PROP_RENDERER_HDR_HEADROOM_FLOAT: *u8 = "SDL.renderer.HDR_headroom";
pub const SDL_PROP_RENDERER_D3D9_DEVICE_POINTER: *u8 = "SDL.renderer.d3d9.device";
pub const SDL_PROP_RENDERER_D3D11_DEVICE_POINTER: *u8 = "SDL.renderer.d3d11.device";
pub const SDL_PROP_RENDERER_D3D11_SWAPCHAIN_POINTER: *u8 = "SDL.renderer.d3d11.swap_chain";
pub const SDL_PROP_RENDERER_D3D12_DEVICE_POINTER: *u8 = "SDL.renderer.d3d12.device";
pub const SDL_PROP_RENDERER_D3D12_SWAPCHAIN_POINTER: *u8 = "SDL.renderer.d3d12.swap_chain";
pub const SDL_PROP_RENDERER_D3D12_COMMAND_QUEUE_POINTER: *u8 = "SDL.renderer.d3d12.command_queue";
pub const SDL_PROP_RENDERER_METAL_DEVICE_POINTER: *u8 = "SDL.renderer.metal.device";
pub const SDL_PROP_RENDERER_METAL_COMMAND_QUEUE_POINTER: *u8 = "SDL.renderer.metal.command_queue";
pub const SDL_PROP_RENDERER_VULKAN_INSTANCE_POINTER: *u8 = "SDL.renderer.vulkan.instance";
pub const SDL_PROP_RENDERER_VULKAN_SURFACE_NUMBER: *u8 = "SDL.renderer.vulkan.surface";
pub const SDL_PROP_RENDERER_VULKAN_PHYSICAL_DEVICE_POINTER: *u8 = "SDL.renderer.vulkan.physical_device";
pub const SDL_PROP_RENDERER_VULKAN_DEVICE_POINTER: *u8 = "SDL.renderer.vulkan.device";
pub const SDL_PROP_RENDERER_VULKAN_GRAPHICS_QUEUE_FAMILY_INDEX_NUMBER: *u8 = "SDL.renderer.vulkan.graphics_queue_family_index";
pub const SDL_PROP_RENDERER_VULKAN_PRESENT_QUEUE_FAMILY_INDEX_NUMBER: *u8 = "SDL.renderer.vulkan.present_queue_family_index";
pub const SDL_PROP_RENDERER_VULKAN_SWAPCHAIN_IMAGE_COUNT_NUMBER: *u8 = "SDL.renderer.vulkan.swapchain_image_count";
pub const SDL_PROP_RENDERER_GPU_DEVICE_POINTER: *u8 = "SDL.renderer.gpu.device";

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderOutputSize: fn(renderer: ?*mut SDL_Renderer, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentRenderOutputSize: fn(renderer: ?*mut SDL_Renderer, w: ?*mut c_int, h: ?*mut c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateTexture: fn(
    renderer: ?*mut SDL_Renderer,
    format: SDL_PixelFormat,
    access: SDL_TextureAccess,
    w: c_int,
    h: c_int,
) -> ?*mut SDL_Texture;

@c_import(.{ library = "sdl" })
pub const SDL_CreateTextureFromSurface: fn(
    renderer: ?*mut SDL_Renderer,
    surface: ?*mut SDL_Surface,
) -> ?*mut SDL_Texture;

@c_import(.{ library = "sdl" })
pub const SDL_CreateTextureWithProperties: fn(
    renderer: ?*mut SDL_Renderer,
    props: SDL_PropertiesID,
) -> ?*mut SDL_Texture;

pub const SDL_PROP_TEXTURE_CREATE_COLORSPACE_NUMBER: *u8 = "SDL.texture.create.colorspace";
pub const SDL_PROP_TEXTURE_CREATE_FORMAT_NUMBER: *u8 = "SDL.texture.create.format";
pub const SDL_PROP_TEXTURE_CREATE_ACCESS_NUMBER: *u8 = "SDL.texture.create.access";
pub const SDL_PROP_TEXTURE_CREATE_WIDTH_NUMBER: *u8 = "SDL.texture.create.width";
pub const SDL_PROP_TEXTURE_CREATE_HEIGHT_NUMBER: *u8 = "SDL.texture.create.height";
pub const SDL_PROP_TEXTURE_CREATE_PALETTE_POINTER: *u8 = "SDL.texture.create.palette";
pub const SDL_PROP_TEXTURE_CREATE_SDR_WHITE_POINT_FLOAT: *u8 = "SDL.texture.create.SDR_white_point";
pub const SDL_PROP_TEXTURE_CREATE_HDR_HEADROOM_FLOAT: *u8 = "SDL.texture.create.HDR_headroom";
pub const SDL_PROP_TEXTURE_CREATE_D3D11_TEXTURE_POINTER: *u8 = "SDL.texture.create.d3d11.texture";
pub const SDL_PROP_TEXTURE_CREATE_D3D11_TEXTURE_U_POINTER: *u8 = "SDL.texture.create.d3d11.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_D3D11_TEXTURE_V_POINTER: *u8 = "SDL.texture.create.d3d11.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_D3D12_TEXTURE_POINTER: *u8 = "SDL.texture.create.d3d12.texture";
pub const SDL_PROP_TEXTURE_CREATE_D3D12_TEXTURE_U_POINTER: *u8 = "SDL.texture.create.d3d12.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_D3D12_TEXTURE_V_POINTER: *u8 = "SDL.texture.create.d3d12.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_METAL_PIXELBUFFER_POINTER: *u8 = "SDL.texture.create.metal.pixelbuffer";
pub const SDL_PROP_TEXTURE_CREATE_METAL_TEXTURE_POINTER: *u8 = "SDL.texture.create.metal.texture";
pub const SDL_PROP_TEXTURE_CREATE_METAL_TEXTURE_UV_POINTER: *u8 = "SDL.texture.create.metal.texture_uv";
pub const SDL_PROP_TEXTURE_CREATE_METAL_TEXTURE_U_POINTER: *u8 = "SDL.texture.create.metal.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_METAL_TEXTURE_V_POINTER: *u8 = "SDL.texture.create.metal.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_METAL_TEXTURE_USAGE_NUMBER: *u8 = "SDL.texture.create.metal.texture_usage";
pub const SDL_PROP_TEXTURE_CREATE_OPENGL_TEXTURE_NUMBER: *u8 = "SDL.texture.create.opengl.texture";
pub const SDL_PROP_TEXTURE_CREATE_OPENGL_TEXTURE_UV_NUMBER: *u8 = "SDL.texture.create.opengl.texture_uv";
pub const SDL_PROP_TEXTURE_CREATE_OPENGL_TEXTURE_U_NUMBER: *u8 = "SDL.texture.create.opengl.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_OPENGL_TEXTURE_V_NUMBER: *u8 = "SDL.texture.create.opengl.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_OPENGLES2_TEXTURE_NUMBER: *u8 = "SDL.texture.create.opengles2.texture";
pub const SDL_PROP_TEXTURE_CREATE_OPENGLES2_TEXTURE_UV_NUMBER: *u8 = "SDL.texture.create.opengles2.texture_uv";
pub const SDL_PROP_TEXTURE_CREATE_OPENGLES2_TEXTURE_U_NUMBER: *u8 = "SDL.texture.create.opengles2.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_OPENGLES2_TEXTURE_V_NUMBER: *u8 = "SDL.texture.create.opengles2.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_TEXTURE_NUMBER: *u8 = "SDL.texture.create.vulkan.texture";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_TEXTURE_U_NUMBER: *u8 = "SDL.texture.create.vulkan.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_TEXTURE_V_NUMBER: *u8 = "SDL.texture.create.vulkan.texture_v";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_LAYOUT_NUMBER: *u8 = "SDL.texture.create.vulkan.layout";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_USAGE_NUMBER: *u8 = "SDL.texture.create.vulkan.usage";
pub const SDL_PROP_TEXTURE_CREATE_VULKAN_ANDROID_HARDWARE_BUFFER_POINTER: *u8 = "SDL.texture.create.vulkan.android_hardware_buffer";
pub const SDL_PROP_TEXTURE_CREATE_GPU_TEXTURE_POINTER: *u8 = "SDL.texture.create.gpu.texture";
pub const SDL_PROP_TEXTURE_CREATE_GPU_TEXTURE_UV_POINTER: *u8 = "SDL.texture.create.gpu.texture_uv";
pub const SDL_PROP_TEXTURE_CREATE_GPU_TEXTURE_U_POINTER: *u8 = "SDL.texture.create.gpu.texture_u";
pub const SDL_PROP_TEXTURE_CREATE_GPU_TEXTURE_V_POINTER: *u8 = "SDL.texture.create.gpu.texture_v";

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureProperties: fn(texture: ?*mut SDL_Texture) -> SDL_PropertiesID;

pub const SDL_PROP_TEXTURE_COLORSPACE_NUMBER: *u8 = "SDL.texture.colorspace";
pub const SDL_PROP_TEXTURE_FORMAT_NUMBER: *u8 = "SDL.texture.format";
pub const SDL_PROP_TEXTURE_ACCESS_NUMBER: *u8 = "SDL.texture.access";
pub const SDL_PROP_TEXTURE_WIDTH_NUMBER: *u8 = "SDL.texture.width";
pub const SDL_PROP_TEXTURE_HEIGHT_NUMBER: *u8 = "SDL.texture.height";
pub const SDL_PROP_TEXTURE_SDR_WHITE_POINT_FLOAT: *u8 = "SDL.texture.SDR_white_point";
pub const SDL_PROP_TEXTURE_HDR_HEADROOM_FLOAT: *u8 = "SDL.texture.HDR_headroom";
pub const SDL_PROP_TEXTURE_D3D11_TEXTURE_POINTER: *u8 = "SDL.texture.d3d11.texture";
pub const SDL_PROP_TEXTURE_D3D11_TEXTURE_U_POINTER: *u8 = "SDL.texture.d3d11.texture_u";
pub const SDL_PROP_TEXTURE_D3D11_TEXTURE_V_POINTER: *u8 = "SDL.texture.d3d11.texture_v";
pub const SDL_PROP_TEXTURE_D3D12_TEXTURE_POINTER: *u8 = "SDL.texture.d3d12.texture";
pub const SDL_PROP_TEXTURE_D3D12_TEXTURE_U_POINTER: *u8 = "SDL.texture.d3d12.texture_u";
pub const SDL_PROP_TEXTURE_D3D12_TEXTURE_V_POINTER: *u8 = "SDL.texture.d3d12.texture_v";
pub const SDL_PROP_TEXTURE_METAL_TEXTURE_POINTER: *u8 = "SDL.texture.metal.texture";
pub const SDL_PROP_TEXTURE_METAL_TEXTURE_UV_POINTER: *u8 = "SDL.texture.metal.texture_uv";
pub const SDL_PROP_TEXTURE_METAL_TEXTURE_U_POINTER: *u8 = "SDL.texture.metal.texture_u";
pub const SDL_PROP_TEXTURE_METAL_TEXTURE_V_POINTER: *u8 = "SDL.texture.metal.texture_v";
pub const SDL_PROP_TEXTURE_OPENGL_TEXTURE_NUMBER: *u8 = "SDL.texture.opengl.texture";
pub const SDL_PROP_TEXTURE_OPENGL_TEXTURE_UV_NUMBER: *u8 = "SDL.texture.opengl.texture_uv";
pub const SDL_PROP_TEXTURE_OPENGL_TEXTURE_U_NUMBER: *u8 = "SDL.texture.opengl.texture_u";
pub const SDL_PROP_TEXTURE_OPENGL_TEXTURE_V_NUMBER: *u8 = "SDL.texture.opengl.texture_v";
pub const SDL_PROP_TEXTURE_OPENGL_TEXTURE_TARGET_NUMBER: *u8 = "SDL.texture.opengl.target";
pub const SDL_PROP_TEXTURE_OPENGL_TEX_W_FLOAT: *u8 = "SDL.texture.opengl.tex_w";
pub const SDL_PROP_TEXTURE_OPENGL_TEX_H_FLOAT: *u8 = "SDL.texture.opengl.tex_h";
pub const SDL_PROP_TEXTURE_OPENGLES2_TEXTURE_NUMBER: *u8 = "SDL.texture.opengles2.texture";
pub const SDL_PROP_TEXTURE_OPENGLES2_TEXTURE_UV_NUMBER: *u8 = "SDL.texture.opengles2.texture_uv";
pub const SDL_PROP_TEXTURE_OPENGLES2_TEXTURE_U_NUMBER: *u8 = "SDL.texture.opengles2.texture_u";
pub const SDL_PROP_TEXTURE_OPENGLES2_TEXTURE_V_NUMBER: *u8 = "SDL.texture.opengles2.texture_v";
pub const SDL_PROP_TEXTURE_OPENGLES2_TEXTURE_TARGET_NUMBER: *u8 = "SDL.texture.opengles2.target";
pub const SDL_PROP_TEXTURE_VULKAN_TEXTURE_NUMBER: *u8 = "SDL.texture.vulkan.texture";
pub const SDL_PROP_TEXTURE_VULKAN_TEXTURE_U_NUMBER: *u8 = "SDL.texture.vulkan.texture_u";
pub const SDL_PROP_TEXTURE_VULKAN_TEXTURE_V_NUMBER: *u8 = "SDL.texture.vulkan.texture_v";
pub const SDL_PROP_TEXTURE_GPU_TEXTURE_POINTER: *u8 = "SDL.texture.gpu.texture";
pub const SDL_PROP_TEXTURE_GPU_TEXTURE_UV_POINTER: *u8 = "SDL.texture.gpu.texture_uv";
pub const SDL_PROP_TEXTURE_GPU_TEXTURE_U_POINTER: *u8 = "SDL.texture.gpu.texture_u";
pub const SDL_PROP_TEXTURE_GPU_TEXTURE_V_POINTER: *u8 = "SDL.texture.gpu.texture_v";

@c_import(.{ library = "sdl" })
pub const SDL_GetRendererFromTexture: fn(texture: ?*mut SDL_Texture) -> ?*mut SDL_Renderer;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureSize: fn(texture: ?*mut SDL_Texture, w: ?*mut c_float, h: ?*mut c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTexturePalette: fn(texture: ?*mut SDL_Texture, palette: ?*mut SDL_Palette) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTexturePalette: fn(texture: ?*mut SDL_Texture) -> ?*mut SDL_Palette;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureColorMod: fn(texture: ?*mut SDL_Texture, r: Uint8, g: Uint8, b: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureColorModFloat: fn(texture: ?*mut SDL_Texture, r: c_float, g: c_float, b: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureColorMod: fn(texture: ?*mut SDL_Texture, r: ?*mut u8, g: ?*mut u8, b: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureColorModFloat: fn(
    texture: ?*mut SDL_Texture,
    r: ?*mut c_float,
    g: ?*mut c_float,
    b: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureAlphaMod: fn(texture: ?*mut SDL_Texture, alpha: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureAlphaModFloat: fn(texture: ?*mut SDL_Texture, alpha: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureAlphaMod: fn(texture: ?*mut SDL_Texture, alpha: ?*mut u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureAlphaModFloat: fn(texture: ?*mut SDL_Texture, alpha: ?*mut c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureBlendMode: fn(texture: ?*mut SDL_Texture, blendMode: SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureBlendMode: fn(texture: ?*mut SDL_Texture, blendMode: ?*mut SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTextureScaleMode: fn(texture: ?*mut SDL_Texture, scaleMode: SDL_ScaleMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetTextureScaleMode: fn(texture: ?*mut SDL_Texture, scaleMode: ?*mut SDL_ScaleMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateTexture: fn(texture: ?*mut SDL_Texture, rect: ?*SDL_Rect, pixels: ?*u8, pitch: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateYUVTexture: fn(
    texture: ?*mut SDL_Texture,
    rect: ?*SDL_Rect,
    Yplane: ?*u8,
    Ypitch: c_int,
    Uplane: ?*u8,
    Upitch: c_int,
    Vplane: ?*u8,
    Vpitch: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateNVTexture: fn(
    texture: ?*mut SDL_Texture,
    rect: ?*SDL_Rect,
    Yplane: ?*u8,
    Ypitch: c_int,
    UVplane: ?*u8,
    UVpitch: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LockTexture: fn(
    texture: ?*mut SDL_Texture,
    rect: ?*SDL_Rect,
    pixels: ?*mut ?*mut u8,
    pitch: ?*mut c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_LockTextureToSurface: fn(
    texture: ?*mut SDL_Texture,
    rect: ?*SDL_Rect,
    surface: ?*mut ?*mut SDL_Surface,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_UnlockTexture: fn(texture: ?*mut SDL_Texture);

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderTarget: fn(renderer: ?*mut SDL_Renderer, texture: ?*mut SDL_Texture) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderTarget: fn(renderer: ?*mut SDL_Renderer) -> ?*mut SDL_Texture;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderLogicalPresentation: fn(
    renderer: ?*mut SDL_Renderer,
    w: c_int,
    h: c_int,
    mode: SDL_RendererLogicalPresentation,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderLogicalPresentation: fn(
    renderer: ?*mut SDL_Renderer,
    w: ?*mut c_int,
    h: ?*mut c_int,
    mode: ?*mut SDL_RendererLogicalPresentation,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderLogicalPresentationRect: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderCoordinatesFromWindow: fn(
    renderer: ?*mut SDL_Renderer,
    window_x: c_float,
    window_y: c_float,
    x: ?*mut c_float,
    y: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderCoordinatesToWindow: fn(
    renderer: ?*mut SDL_Renderer,
    x: c_float,
    y: c_float,
    window_x: ?*mut c_float,
    window_y: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ConvertEventToRenderCoordinates: fn(renderer: ?*mut SDL_Renderer, event: ?*mut SDL_Event) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderViewport: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderViewport: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderViewportFloat: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderViewportFloat: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderViewportSet: fn(renderer: ?*mut SDL_Renderer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderSafeArea: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderClipRect: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderClipRect: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_Rect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderClipRectFloat: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderClipRectFloat: fn(renderer: ?*mut SDL_Renderer, rect: ?*mut SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderClipEnabled: fn(renderer: ?*mut SDL_Renderer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderScale: fn(renderer: ?*mut SDL_Renderer, scaleX: c_float, scaleY: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderScale: fn(renderer: ?*mut SDL_Renderer, scaleX: ?*mut c_float, scaleY: ?*mut c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderDrawColor: fn(renderer: ?*mut SDL_Renderer, r: Uint8, g: Uint8, b: Uint8, a: Uint8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderDrawColorFloat: fn(
    renderer: ?*mut SDL_Renderer,
    r: c_float,
    g: c_float,
    b: c_float,
    a: c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderDrawColor: fn(
    renderer: ?*mut SDL_Renderer,
    r: ?*mut u8,
    g: ?*mut u8,
    b: ?*mut u8,
    a: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderDrawColorFloat: fn(
    renderer: ?*mut SDL_Renderer,
    r: ?*mut c_float,
    g: ?*mut c_float,
    b: ?*mut c_float,
    a: ?*mut c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderColorScale: fn(renderer: ?*mut SDL_Renderer, scale: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderColorScale: fn(renderer: ?*mut SDL_Renderer, scale: ?*mut c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderDrawBlendMode: fn(renderer: ?*mut SDL_Renderer, blendMode: SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderDrawBlendMode: fn(renderer: ?*mut SDL_Renderer, blendMode: ?*mut SDL_BlendMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderClear: fn(renderer: ?*mut SDL_Renderer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderPoint: fn(renderer: ?*mut SDL_Renderer, x: c_float, y: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderPoints: fn(renderer: ?*mut SDL_Renderer, points: ?*SDL_FPoint, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderLine: fn(renderer: ?*mut SDL_Renderer, x1: c_float, y1: c_float, x2: c_float, y2: c_float) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderLines: fn(renderer: ?*mut SDL_Renderer, points: ?*SDL_FPoint, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderRect: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderRects: fn(renderer: ?*mut SDL_Renderer, rects: ?*SDL_FRect, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderFillRect: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_FRect) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderFillRects: fn(renderer: ?*mut SDL_Renderer, rects: ?*SDL_FRect, count: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTexture: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    dstrect: ?*SDL_FRect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTextureRotated: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    dstrect: ?*SDL_FRect,
    angle: c_double,
    center: ?*SDL_FPoint,
    flip: SDL_FlipMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTextureAffine: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    origin: ?*SDL_FPoint,
    right: ?*SDL_FPoint,
    down: ?*SDL_FPoint,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTextureTiled: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    scale: c_float,
    dstrect: ?*SDL_FRect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTexture9Grid: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    left_width: c_float,
    right_width: c_float,
    top_height: c_float,
    bottom_height: c_float,
    scale: c_float,
    dstrect: ?*SDL_FRect,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderTexture9GridTiled: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    srcrect: ?*SDL_FRect,
    left_width: c_float,
    right_width: c_float,
    top_height: c_float,
    bottom_height: c_float,
    scale: c_float,
    dstrect: ?*SDL_FRect,
    tileScale: c_float,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderGeometry: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    vertices: ?*SDL_Vertex,
    num_vertices: c_int,
    indices: ?*c_int,
    num_indices: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderGeometryRaw: fn(
    renderer: ?*mut SDL_Renderer,
    texture: ?*mut SDL_Texture,
    xy: ?*c_float,
    xy_stride: c_int,
    color: ?*SDL_FColor,
    color_stride: c_int,
    uv: ?*c_float,
    uv_stride: c_int,
    num_vertices: c_int,
    indices: ?*u8,
    num_indices: c_int,
    size_indices: c_int,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderTextureAddressMode: fn(
    renderer: ?*mut SDL_Renderer,
    u_mode: SDL_TextureAddressMode,
    v_mode: SDL_TextureAddressMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderTextureAddressMode: fn(
    renderer: ?*mut SDL_Renderer,
    u_mode: ?*mut SDL_TextureAddressMode,
    v_mode: ?*mut SDL_TextureAddressMode,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderReadPixels: fn(renderer: ?*mut SDL_Renderer, rect: ?*SDL_Rect) -> ?*mut SDL_Surface;

@c_import(.{ library = "sdl" })
pub const SDL_RenderPresent: fn(renderer: ?*mut SDL_Renderer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyTexture: fn(texture: ?*mut SDL_Texture);

@c_import(.{ library = "sdl" })
pub const SDL_DestroyRenderer: fn(renderer: ?*mut SDL_Renderer);

@c_import(.{ library = "sdl" })
pub const SDL_FlushRenderer: fn(renderer: ?*mut SDL_Renderer) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderMetalLayer: fn(renderer: ?*mut SDL_Renderer) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderMetalCommandEncoder: fn(renderer: ?*mut SDL_Renderer) -> ?*mut u8;

@c_import(.{ library = "sdl" })
pub const SDL_AddVulkanRenderSemaphores: fn(
    renderer: ?*mut SDL_Renderer,
    wait_stage_mask: Uint32,
    wait_semaphore: Sint64,
    signal_semaphore: Sint64,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetRenderVSync: fn(renderer: ?*mut SDL_Renderer, vsync: c_int) -> b8;

pub const SDL_RENDERER_VSYNC_DISABLED: c_int = 0;
pub const SDL_RENDERER_VSYNC_ADAPTIVE: c_int = -1;

@c_import(.{ library = "sdl" })
pub const SDL_GetRenderVSync: fn(renderer: ?*mut SDL_Renderer, vsync: ?*mut c_int) -> b8;

pub const SDL_DEBUG_TEXT_FONT_CHARACTER_SIZE: c_int = 8;

@c_import(.{ library = "sdl" })
pub const SDL_RenderDebugText: fn(renderer: ?*mut SDL_Renderer, x: c_float, y: c_float, str: ?*u8) -> b8;

@c_import(.{ library = "sdl", variadic = true })
pub const SDL_RenderDebugTextFormat: fn(renderer: ?*mut SDL_Renderer, x: c_float, y: c_float, fmt: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetDefaultTextureScaleMode: fn(renderer: ?*mut SDL_Renderer, scale_mode: SDL_ScaleMode) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetDefaultTextureScaleMode: fn(renderer: ?*mut SDL_Renderer, scale_mode: ?*mut SDL_ScaleMode) -> b8;

@c_layout
pub const SDL_GPURenderStateCreateInfo := struct {
    fragment_shader: ?*mut SDL_GPUShader = .none;
    num_sampler_bindings: Sint32 = 0;
    sampler_bindings: ?*SDL_GPUTextureSamplerBinding = .none;
    num_storage_textures: Sint32 = 0;
    storage_textures: ?*?*mut SDL_GPUTexture = .none;
    num_storage_buffers: Sint32 = 0;
    storage_buffers: ?*?*mut SDL_GPUBuffer = .none;
    props: SDL_PropertiesID = 0;
};

@opaque
pub const SDL_GPURenderState := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_CreateGPURenderState: fn(
    renderer: ?*mut SDL_Renderer,
    createinfo: ?*SDL_GPURenderStateCreateInfo,
) -> ?*mut SDL_GPURenderState;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPURenderStateSamplerBindings: fn(
    state: ?*mut SDL_GPURenderState,
    num_sampler_bindings: c_int,
    sampler_bindings: ?*SDL_GPUTextureSamplerBinding,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPURenderStateStorageTextures: fn(
    state: ?*mut SDL_GPURenderState,
    num_storage_textures: c_int,
    storage_textures: ?*?*mut SDL_GPUTexture,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPURenderStateStorageBuffers: fn(
    state: ?*mut SDL_GPURenderState,
    num_storage_buffers: c_int,
    storage_buffers: ?*?*mut SDL_GPUBuffer,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPURenderStateFragmentUniforms: fn(
    state: ?*mut SDL_GPURenderState,
    slot_index: Uint32,
    data: ?*u8,
    length: Uint32,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetGPURenderState: fn(renderer: ?*mut SDL_Renderer, state: ?*mut SDL_GPURenderState) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DestroyGPURenderState: fn(state: ?*mut SDL_GPURenderState);

@c_layout
pub const SDL_StorageInterface := struct {
    version: Uint32 = 0;
    close: ?c_fn(fn(argument_0: ?*mut u8) -> b8) = .none;
    ready: ?c_fn(fn(argument_0: ?*mut u8) -> b8) = .none;
    enumerate: ?c_fn(
        fn(
            argument_0: ?*mut u8,
            argument_1: ?*u8,
            argument_2: SDL_EnumerateDirectoryCallback,
            argument_3: ?*mut u8,
        ) -> b8,
    ) = .none;
    info: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*mut SDL_PathInfo) -> b8) = .none;
    read_file: ?c_fn(
        fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*mut u8, argument_3: Uint64) -> b8,
    ) = .none;
    write_file: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8, argument_3: Uint64) -> b8) = .none;
    mkdir: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8) -> b8) = .none;
    remove: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8) -> b8) = .none;
    rename: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8) -> b8) = .none;
    copy: ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*u8, argument_2: ?*u8) -> b8) = .none;
    space_remaining: ?c_fn(fn(argument_0: ?*mut u8) -> Uint64) = .none;
};

@opaque
pub const SDL_Storage := struct {};

@c_import(.{ library = "sdl" })
pub const SDL_OpenTitleStorage: fn(override: ?*u8, props: SDL_PropertiesID) -> ?*mut SDL_Storage;

@c_import(.{ library = "sdl" })
pub const SDL_OpenUserStorage: fn(org: ?*u8, app: ?*u8, props: SDL_PropertiesID) -> ?*mut SDL_Storage;

@c_import(.{ library = "sdl" })
pub const SDL_OpenFileStorage: fn(path: ?*u8) -> ?*mut SDL_Storage;

@c_import(.{ library = "sdl" })
pub const SDL_OpenStorage: fn(iface: ?*SDL_StorageInterface, userdata: ?*mut u8) -> ?*mut SDL_Storage;

@c_import(.{ library = "sdl" })
pub const SDL_CloseStorage: fn(storage: ?*mut SDL_Storage) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_StorageReady: fn(storage: ?*mut SDL_Storage) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetStorageFileSize: fn(storage: ?*mut SDL_Storage, path: ?*u8, length: ?*mut Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_ReadStorageFile: fn(storage: ?*mut SDL_Storage, path: ?*u8, destination: ?*mut u8, length: Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_WriteStorageFile: fn(storage: ?*mut SDL_Storage, path: ?*u8, source: ?*u8, length: Uint64) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CreateStorageDirectory: fn(storage: ?*mut SDL_Storage, path: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_EnumerateStorageDirectory: fn(
    storage: ?*mut SDL_Storage,
    path: ?*u8,
    callback: SDL_EnumerateDirectoryCallback,
    userdata: ?*mut u8,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveStoragePath: fn(storage: ?*mut SDL_Storage, path: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_RenameStoragePath: fn(storage: ?*mut SDL_Storage, oldpath: ?*u8, newpath: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_CopyStorageFile: fn(storage: ?*mut SDL_Storage, oldpath: ?*u8, newpath: ?*u8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetStoragePathInfo: fn(storage: ?*mut SDL_Storage, path: ?*u8, info: ?*mut SDL_PathInfo) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetStorageSpaceRemaining: fn(storage: ?*mut SDL_Storage) -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_GlobStorageDirectory: fn(
    storage: ?*mut SDL_Storage,
    path: ?*u8,
    pattern: ?*u8,
    flags: SDL_GlobFlags,
    count: ?*mut c_int,
) -> ?*mut ?*mut u8;

@opaque
pub const _XEvent := struct {};

pub const XEvent := _XEvent;
pub const SDL_X11EventHook := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut XEvent) -> b8);

@c_import(.{ library = "sdl" })
pub const SDL_SetX11EventHook: fn(callback: SDL_X11EventHook, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_SetLinuxThreadPriority: fn(threadID: Sint64, priority: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetLinuxThreadPriorityAndPolicy: fn(threadID: Sint64, sdlPriority: c_int, schedPolicy: c_int) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_IsPhone: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_IsTablet: fn() -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_IsTV: fn() -> b8;

pub const SDL_FormFactor := enum open u32 {
    SDL_FORMFACTOR_UNKNOWN = 0;
    SDL_FORMFACTOR_DESKTOP = 1;
    SDL_FORMFACTOR_LAPTOP = 2;
    SDL_FORMFACTOR_PHONE = 3;
    SDL_FORMFACTOR_TABLET = 4;
    SDL_FORMFACTOR_CONSOLE = 5;
    SDL_FORMFACTOR_HANDHELD = 6;
    SDL_FORMFACTOR_WATCH = 7;
    SDL_FORMFACTOR_TV = 8;
    SDL_FORMFACTOR_HEADSET = 9;
    SDL_FORMFACTOR_CAR = 10;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetDeviceFormFactor: fn() -> SDL_FormFactor;

@c_import(.{ library = "sdl" })
pub const SDL_GetDeviceFormFactorName: fn(form_factor: SDL_FormFactor) -> ?*u8;

pub const SDL_Sandbox := enum open u32 {
    SDL_SANDBOX_NONE = 0;
    SDL_SANDBOX_UNKNOWN_CONTAINER = 1;
    SDL_SANDBOX_FLATPAK = 2;
    SDL_SANDBOX_SNAP = 3;
    SDL_SANDBOX_MACOS = 4;
    SDL_SANDBOX_LOMIRI = 5;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetSandbox: fn() -> SDL_Sandbox;

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationWillTerminate: fn();

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationDidReceiveMemoryWarning: fn();

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationWillEnterBackground: fn();

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationDidEnterBackground: fn();

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationWillEnterForeground: fn();

@c_import(.{ library = "sdl" })
pub const SDL_OnApplicationDidEnterForeground: fn();

@c_import(.{ library = "sdl" })
pub const SDL_IsUbuntuTouch: fn() -> b8;

pub const SDL_PROP_GLOBAL_SYSTEM_UBUNTU_TOUCH_APPID_STRING: *u8 = "SDL.system.ubuntu_touch.appid";
pub const SDL_PROP_GLOBAL_SYSTEM_UBUNTU_TOUCH_HOOK_STRING: *u8 = "SDL.system.ubuntu_touch.hook";
pub const SDL_PROP_GLOBAL_SYSTEM_UBUNTU_TOUCH_APP_VERSION_STRING: *u8 = "SDL.system.ubuntu_touch.app_version";

@c_layout
pub const SDL_DateTime := struct {
    year: c_int = 0;
    month: c_int = 0;
    day: c_int = 0;
    hour: c_int = 0;
    minute: c_int = 0;
    second: c_int = 0;
    nanosecond: c_int = 0;
    day_of_week: c_int = 0;
    utc_offset: c_int = 0;
};

pub const SDL_DateFormat := enum open u32 {
    SDL_DATE_FORMAT_YYYYMMDD = 0;
    SDL_DATE_FORMAT_DDMMYYYY = 1;
    SDL_DATE_FORMAT_MMDDYYYY = 2;
};

pub const SDL_TimeFormat := enum open u32 {
    SDL_TIME_FORMAT_24HR = 0;
    SDL_TIME_FORMAT_12HR = 1;
};

@c_import(.{ library = "sdl" })
pub const SDL_GetDateTimeLocalePreferences: fn(
    dateFormat: ?*mut SDL_DateFormat,
    timeFormat: ?*mut SDL_TimeFormat,
) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_GetCurrentTime: fn(ticks: ?*mut SDL_Time) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_TimeToDateTime: fn(ticks: SDL_Time, dt: ?*mut SDL_DateTime, localTime: b8) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_DateTimeToTime: fn(dt: ?*SDL_DateTime, ticks: ?*mut SDL_Time) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_TimeToWindows: fn(ticks: SDL_Time, dwLowDateTime: ?*mut Uint32, dwHighDateTime: ?*mut Uint32);

@c_import(.{ library = "sdl" })
pub const SDL_TimeFromWindows: fn(dwLowDateTime: Uint32, dwHighDateTime: Uint32) -> SDL_Time;

@c_import(.{ library = "sdl" })
pub const SDL_GetDaysInMonth: fn(year: c_int, month: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetDayOfYear: fn(year: c_int, month: c_int, day: c_int) -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetDayOfWeek: fn(year: c_int, month: c_int, day: c_int) -> c_int;

pub const SDL_MS_PER_SECOND: c_int = 1000;
pub const SDL_US_PER_SECOND: c_int = 1000000;
pub const SDL_NS_PER_SECOND: c_longlong = 1000000000;
pub const SDL_NS_PER_MS: c_int = 1000000;
pub const SDL_NS_PER_US: c_int = 1000;

@c_import(.{ library = "sdl" })
pub const SDL_GetTicks: fn() -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_GetTicksNS: fn() -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_GetPerformanceCounter: fn() -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_GetPerformanceFrequency: fn() -> Uint64;

@c_import(.{ library = "sdl" })
pub const SDL_Delay: fn(ms: Uint32);

@c_import(.{ library = "sdl" })
pub const SDL_DelayNS: fn(ns: Uint64);

@c_import(.{ library = "sdl" })
pub const SDL_DelayPrecise: fn(ns: Uint64);

pub const SDL_TimerID := Uint32;
pub const SDL_TimerCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: SDL_TimerID, argument_2: Uint32) -> Uint32);

@c_import(.{ library = "sdl" })
pub const SDL_AddTimer: fn(interval: Uint32, callback: SDL_TimerCallback, userdata: ?*mut u8) -> SDL_TimerID;

pub const SDL_NSTimerCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: SDL_TimerID, argument_2: Uint64) -> Uint64);

@c_import(.{ library = "sdl" })
pub const SDL_AddTimerNS: fn(interval: Uint64, callback: SDL_NSTimerCallback, userdata: ?*mut u8) -> SDL_TimerID;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveTimer: fn(id: SDL_TimerID) -> b8;

@opaque
pub const SDL_Tray := struct {};

@opaque
pub const SDL_TrayMenu := struct {};

@opaque
pub const SDL_TrayEntry := struct {};

pub const SDL_TrayEntryFlags := Uint32;
pub const SDL_TRAYENTRY_BUTTON: c_uint = 1;
pub const SDL_TRAYENTRY_CHECKBOX: c_uint = 2;
pub const SDL_TRAYENTRY_SUBMENU: c_uint = 4;
pub const SDL_TRAYENTRY_DISABLED: c_uint = 2147483648;
pub const SDL_TRAYENTRY_CHECKED: c_uint = 1073741824;
pub const SDL_TrayCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_TrayEntry));
pub const SDL_TrayClickCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: ?*mut SDL_Tray) -> b8);

@c_import(.{ library = "sdl" })
pub const SDL_CreateTray: fn(icon: ?*mut SDL_Surface, tooltip: ?*u8) -> ?*mut SDL_Tray;

@c_import(.{ library = "sdl" })
pub const SDL_CreateTrayWithProperties: fn(props: SDL_PropertiesID) -> ?*mut SDL_Tray;

pub const SDL_PROP_TRAY_CREATE_ICON_POINTER: *u8 = "SDL.tray.create.icon";
pub const SDL_PROP_TRAY_CREATE_TOOLTIP_STRING: *u8 = "SDL.tray.create.tooltip";
pub const SDL_PROP_TRAY_CREATE_USERDATA_POINTER: *u8 = "SDL.tray.create.userdata";
pub const SDL_PROP_TRAY_CREATE_LEFTCLICK_CALLBACK_POINTER: *u8 = "SDL.tray.create.leftclick_callback";
pub const SDL_PROP_TRAY_CREATE_RIGHTCLICK_CALLBACK_POINTER: *u8 = "SDL.tray.create.rightclick_callback";
pub const SDL_PROP_TRAY_CREATE_MIDDLECLICK_CALLBACK_POINTER: *u8 = "SDL.tray.create.middleclick_callback";

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayIcon: fn(tray: ?*mut SDL_Tray, icon: ?*mut SDL_Surface);

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayTooltip: fn(tray: ?*mut SDL_Tray, tooltip: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_CreateTrayMenu: fn(tray: ?*mut SDL_Tray) -> ?*mut SDL_TrayMenu;

@c_import(.{ library = "sdl" })
pub const SDL_CreateTraySubmenu: fn(entry: ?*mut SDL_TrayEntry) -> ?*mut SDL_TrayMenu;

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayMenu: fn(tray: ?*mut SDL_Tray) -> ?*mut SDL_TrayMenu;

@c_import(.{ library = "sdl" })
pub const SDL_GetTraySubmenu: fn(entry: ?*mut SDL_TrayEntry) -> ?*mut SDL_TrayMenu;

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayEntries: fn(menu: ?*mut SDL_TrayMenu, count: ?*mut c_int) -> ?*mut ?*SDL_TrayEntry;

@c_import(.{ library = "sdl" })
pub const SDL_RemoveTrayEntry: fn(entry: ?*mut SDL_TrayEntry);

@c_import(.{ library = "sdl" })
pub const SDL_InsertTrayEntryAt: fn(
    menu: ?*mut SDL_TrayMenu,
    pos: c_int,
    label: ?*u8,
    flags: SDL_TrayEntryFlags,
) -> ?*mut SDL_TrayEntry;

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayEntryLabel: fn(entry: ?*mut SDL_TrayEntry, label: ?*u8);

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayEntryLabel: fn(entry: ?*mut SDL_TrayEntry) -> ?*u8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayEntryChecked: fn(entry: ?*mut SDL_TrayEntry, checked: b8);

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayEntryChecked: fn(entry: ?*mut SDL_TrayEntry) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayEntryEnabled: fn(entry: ?*mut SDL_TrayEntry, enabled: b8);

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayEntryEnabled: fn(entry: ?*mut SDL_TrayEntry) -> b8;

@c_import(.{ library = "sdl" })
pub const SDL_SetTrayEntryCallback: fn(entry: ?*mut SDL_TrayEntry, callback: SDL_TrayCallback, userdata: ?*mut u8);

@c_import(.{ library = "sdl" })
pub const SDL_ClickTrayEntry: fn(entry: ?*mut SDL_TrayEntry);

@c_import(.{ library = "sdl" })
pub const SDL_DestroyTray: fn(tray: ?*mut SDL_Tray);

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayEntryParent: fn(entry: ?*mut SDL_TrayEntry) -> ?*mut SDL_TrayMenu;

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayMenuParentEntry: fn(menu: ?*mut SDL_TrayMenu) -> ?*mut SDL_TrayEntry;

@c_import(.{ library = "sdl" })
pub const SDL_GetTrayMenuParentTray: fn(menu: ?*mut SDL_TrayMenu) -> ?*mut SDL_Tray;

@c_import(.{ library = "sdl" })
pub const SDL_UpdateTrays: fn();

pub const SDL_MAJOR_VERSION: c_int = 3;
pub const SDL_MINOR_VERSION: c_int = 5;
pub const SDL_MICRO_VERSION: c_int = 0;
pub const SDL_VERSION: c_int = 3005000;

@c_import(.{ library = "sdl" })
pub const SDL_GetVersion: fn() -> c_int;

@c_import(.{ library = "sdl" })
pub const SDL_GetRevision: fn() -> ?*u8;
