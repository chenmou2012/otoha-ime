# Otoha 跨前端共享 C++ 核心静态库（供 fcitx5-otoha 与 librime-otoha 共用）
# 许可证：GPL-3.0-or-later

cmake_minimum_required(VERSION 3.18)

if(NOT TARGET otoha_common)
  add_library(otoha_common STATIC
    "${CMAKE_CURRENT_LIST_DIR}/ipc_client.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/runtime_autostart.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/client_core.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/preedit_utils.cpp"
  )
  set_target_properties(otoha_common PROPERTIES
    POSITION_INDEPENDENT_CODE ON
    CXX_STANDARD 17
    CXX_STANDARD_REQUIRED ON
  )
  target_include_directories(otoha_common PUBLIC "${CMAKE_CURRENT_LIST_DIR}")

  if(TARGET nlohmann_json::nlohmann_json)
    target_link_libraries(otoha_common PUBLIC nlohmann_json::nlohmann_json)
  elseif(DEFINED JSON_INCLUDE_DIR AND EXISTS "${JSON_INCLUDE_DIR}")
    target_include_directories(otoha_common PUBLIC "${JSON_INCLUDE_DIR}")
  elseif(EXISTS "/usr/include/nlohmann/json.hpp")
    target_include_directories(otoha_common PUBLIC "/usr/include")
  elseif(EXISTS "${CMAKE_CURRENT_LIST_DIR}/../../.deps/json.hpp")
    target_include_directories(otoha_common PUBLIC "${CMAKE_CURRENT_LIST_DIR}/../../.deps")
  endif()

  if(WIN32)
    target_link_libraries(otoha_common PUBLIC advapi32 shell32 user32)
    if(MSVC)
      target_compile_options(otoha_common PRIVATE /utf-8)
    endif()
  endif()
endif()
