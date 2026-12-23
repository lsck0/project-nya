// Written by `nya bind SDL.h`, never by hand, for x86_64-linux. The header's inline functions, each under a name a
// linker sees.
#include "SDL3/SDL.h"

_Bool nya_inline_SDL_size_mul_check_overflow(size_t a0, size_t a1, size_t *a2) { return (SDL_size_mul_check_overflow)(a0, a1, a2); }
_Bool nya_inline_SDL_size_mul_check_overflow_builtin(size_t a0, size_t a1, size_t *a2) { return (SDL_size_mul_check_overflow_builtin)(a0, a1, a2); }
_Bool nya_inline_SDL_size_add_check_overflow(size_t a0, size_t a1, size_t *a2) { return (SDL_size_add_check_overflow)(a0, a1, a2); }
_Bool nya_inline_SDL_size_add_check_overflow_builtin(size_t a0, size_t a1, size_t *a2) { return (SDL_size_add_check_overflow_builtin)(a0, a1, a2); }
float nya_inline_SDL_SwapFloat(float a0) { return (SDL_SwapFloat)(a0); }
int nya_inline_SDL_MostSignificantBitIndex32(Uint32 a0) { return (SDL_MostSignificantBitIndex32)(a0); }
_Bool nya_inline_SDL_HasExactlyOneBitSet32(Uint32 a0) { return (SDL_HasExactlyOneBitSet32)(a0); }
void nya_inline_SDL_RectToFRect(const SDL_Rect *a0, SDL_FRect *a1) { (SDL_RectToFRect)(a0, a1); }
_Bool nya_inline_SDL_PointInRect(const SDL_Point *a0, const SDL_Rect *a1) { return (SDL_PointInRect)(a0, a1); }
_Bool nya_inline_SDL_RectEmpty(const SDL_Rect *a0) { return (SDL_RectEmpty)(a0); }
_Bool nya_inline_SDL_RectsEqual(const SDL_Rect *a0, const SDL_Rect *a1) { return (SDL_RectsEqual)(a0, a1); }
_Bool nya_inline_SDL_PointInRectFloat(const SDL_FPoint *a0, const SDL_FRect *a1) { return (SDL_PointInRectFloat)(a0, a1); }
_Bool nya_inline_SDL_RectEmptyFloat(const SDL_FRect *a0) { return (SDL_RectEmptyFloat)(a0); }
_Bool nya_inline_SDL_RectsEqualEpsilon(const SDL_FRect *a0, const SDL_FRect *a1, float a2) { return (SDL_RectsEqualEpsilon)(a0, a1, a2); }
_Bool nya_inline_SDL_RectsEqualFloat(const SDL_FRect *a0, const SDL_FRect *a1) { return (SDL_RectsEqualFloat)(a0, a1); }
