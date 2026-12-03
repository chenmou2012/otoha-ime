cmake_minimum_required(VERSION 3.20)
project(otoha_windows_weasel LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# 构建跨平台 librime-otoha 静态插件（供 Windows 定制小狼毫 Weasel 联编或独立编译检查使用）
if(NOT DEFINED LIBRIME_SRC OR NOT DEFINED JSON_INCLUDE_DIR)
  message(FATAL_ERROR "请指定 LIBRIME_SRC 与 JSON_INCLUDE_DIR 以构建 rime-otoha 静态插件")
endif()

add_subdirectory("${CMAKE_CURRENT_SOURCE_DIR}/../common" "${CMAKE_CURRENT_BINARY_DIR}/otoha_common")
add_library(rime-otoha STATIC
  module.cpp
  weasel_runtime.cpp
  processor.cpp
  translator.cpp
)
set_target_properties(rime-otoha PROPERTIES CXX_STANDARD 17)
target_include_directories(rime-otoha PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}" "${LIBRIME_SRC}" "${JSON_INCLUDE_DIR}")
target_link_libraries(rime-otoha PUBLIC otoha_common)
