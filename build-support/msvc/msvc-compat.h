/* Force-included into every MSVC compile of CMake-built C dependencies (see
 * .cargo/config.toml and toolchain.cmake next to this file). espeak-ng, built by espeak-rs-sys for text-to-speech, has compat
 * headers that use `#if __has_include_next(<...>)`. MSVC has no such macro and
 * since Visual Studio 2026 rejects the call (error C7780). Treat it as "not
 * found": MSVC doesn't ship unistd.h, endian.h or getopt.h anyway. */
#ifndef __has_include_next
#define __has_include_next(x) 0
#endif
