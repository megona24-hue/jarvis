/* Force-included into every MSVC compile in CI (see the CL variable in the
 * workflows). espeak-ng, built by espeak-rs-sys for text-to-speech, has compat
 * headers that use `#if __has_include_next(<...>)`. MSVC has no such macro and
 * since Visual Studio 2026 rejects the call (error C7780). Treat it as "not
 * found": MSVC doesn't ship unistd.h, endian.h or getopt.h anyway. */
#ifndef __has_include_next
#define __has_include_next(x) 0
#endif
