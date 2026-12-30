// Written by `nya bind SDL.h`, never by hand, for x86_64-linux. The header's inline functions, each under a name a
// linker sees.
#include "SDL3/SDL.h"

_Bool nya_inline_SDL_size_mul_check_overflow(size_t nya_a0, size_t nya_a1, size_t *nya_a2) { return (SDL_size_mul_check_overflow)(nya_a0, nya_a1, nya_a2); }
_Bool nya_inline_SDL_size_mul_check_overflow_builtin(size_t nya_a0, size_t nya_a1, size_t *nya_a2) { return (SDL_size_mul_check_overflow_builtin)(nya_a0, nya_a1, nya_a2); }
_Bool nya_inline_SDL_size_add_check_overflow(size_t nya_a0, size_t nya_a1, size_t *nya_a2) { return (SDL_size_add_check_overflow)(nya_a0, nya_a1, nya_a2); }
_Bool nya_inline_SDL_size_add_check_overflow_builtin(size_t nya_a0, size_t nya_a1, size_t *nya_a2) { return (SDL_size_add_check_overflow_builtin)(nya_a0, nya_a1, nya_a2); }
float nya_inline_SDL_SwapFloat(float nya_a0) { return (SDL_SwapFloat)(nya_a0); }
int nya_inline_SDL_MostSignificantBitIndex32(Uint32 nya_a0) { return (SDL_MostSignificantBitIndex32)(nya_a0); }
_Bool nya_inline_SDL_HasExactlyOneBitSet32(Uint32 nya_a0) { return (SDL_HasExactlyOneBitSet32)(nya_a0); }
void nya_inline_SDL_RectToFRect(const SDL_Rect *nya_a0, SDL_FRect *nya_a1) { (SDL_RectToFRect)(nya_a0, nya_a1); }
_Bool nya_inline_SDL_PointInRect(const SDL_Point *nya_a0, const SDL_Rect *nya_a1) { return (SDL_PointInRect)(nya_a0, nya_a1); }
_Bool nya_inline_SDL_RectEmpty(const SDL_Rect *nya_a0) { return (SDL_RectEmpty)(nya_a0); }
_Bool nya_inline_SDL_RectsEqual(const SDL_Rect *nya_a0, const SDL_Rect *nya_a1) { return (SDL_RectsEqual)(nya_a0, nya_a1); }
_Bool nya_inline_SDL_PointInRectFloat(const SDL_FPoint *nya_a0, const SDL_FRect *nya_a1) { return (SDL_PointInRectFloat)(nya_a0, nya_a1); }
_Bool nya_inline_SDL_RectEmptyFloat(const SDL_FRect *nya_a0) { return (SDL_RectEmptyFloat)(nya_a0); }
_Bool nya_inline_SDL_RectsEqualEpsilon(const SDL_FRect *nya_a0, const SDL_FRect *nya_a1, float nya_a2) { return (SDL_RectsEqualEpsilon)(nya_a0, nya_a1, nya_a2); }
_Bool nya_inline_SDL_RectsEqualFloat(const SDL_FRect *nya_a0, const SDL_FRect *nya_a1) { return (SDL_RectsEqualFloat)(nya_a0, nya_a1); }
