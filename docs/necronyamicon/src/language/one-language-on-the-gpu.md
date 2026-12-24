# One language on the GPU

> **Waits for P10.** This page is the plan of the chapter.

A shader is a nya function with a mark on it. The compiler turns it into SPIR-V while compiling, and the same function
runs on the CPU, so you can test it like any other.

## What you build

The familiar gets eyes that glow in the dark. You write the vertex and the fragment shader in the file the cat lives in,
test the glow on the CPU and draw it.

## Sections

1. Mark a function as a shader and get its SPIR-V as a constant.
2. Share one struct between the program and the shader.
3. Test the shader on the CPU, pixel by pixel.
4. Read the error when shader code reaches for something a GPU does not have.
5. Change the shader while the window is open.

## Rests on

- R-090, R-091, R-092, R-093, R-094, R-095, R-096, R-097, R-406
- `LANGUAGE_SPEC.md`, One language on the GPU
- `COMPILER_SPEC.md`, The SPIR-V backend
