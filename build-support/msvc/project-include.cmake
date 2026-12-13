# Force-include msvc-compat.h (lets espeak-ng build with Visual Studio 2026).
if(MSVC)
  add_compile_options("/FI${CMAKE_CURRENT_LIST_DIR}/msvc-compat.h")
endif()
