# CMake toolchain file for every CMake-built dependency on
# x86_64-pc-windows-msvc (set in .cargo/config.toml, so local builds and CI
# both get it). It only adds a hook that runs after each project() call.
set(CMAKE_PROJECT_INCLUDE "${CMAKE_CURRENT_LIST_DIR}/project-include.cmake")
