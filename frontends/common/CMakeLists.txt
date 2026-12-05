# Otoha 跨前端共享 C++ 核心静态库（供 fcitx5-otoha 与 librime-otoha 共用）
# 静态链接零外部依赖 Rust 共享库 otoha-session，保证三端规则、标点、光标与 IPC 超时策略完全一致。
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
  target_include_directories(otoha_common PUBLIC
    "${CMAKE_CURRENT_LIST_DIR}"
    "${CMAKE_CURRENT_LIST_DIR}/../../crates/otoha-session/include"
  )

  # 定位或按需编译零外部依赖 Rust 静态库 otoha-session
  set(_otoha_repo_root "${CMAKE_CURRENT_LIST_DIR}/../..")
  if(MSVC)
    set(_otoha_session_filename "otoha_session.lib")
  else()
    set(_otoha_session_filename "libotoha_session.a")
  endif()

  if(DEFINED OTOHA_SESSION_LIB AND EXISTS "${OTOHA_SESSION_LIB}")
    set(_otoha_session_resolved "${OTOHA_SESSION_LIB}")
  elseif(EXISTS "${_otoha_repo_root}/target/release/${_otoha_session_filename}")
    set(_otoha_session_resolved "${_otoha_repo_root}/target/release/${_otoha_session_filename}")
  elseif(EXISTS "${_otoha_repo_root}/target/debug/${_otoha_session_filename}")
    set(_otoha_session_resolved "${_otoha_repo_root}/target/debug/${_otoha_session_filename}")
  else()
    find_program(_otoha_cargo_bin cargo)
    if(_otoha_cargo_bin)
      message(STATUS "未发现预编译 ${_otoha_session_filename}，正在调用 cargo 自动构建 otoha-session...")
      execute_process(
        COMMAND "${_otoha_cargo_bin}" build --release --locked -p otoha-session
        WORKING_DIRECTORY "${_otoha_repo_root}"
        RESULT_VARIABLE _otoha_cargo_rc
      )
      if(NOT _otoha_cargo_rc EQUAL 0)
        message(FATAL_ERROR "自动构建 crates/otoha-session 失败（退出码 ${_otoha_cargo_rc}）")
      endif()
      set(_otoha_session_resolved "${_otoha_repo_root}/target/release/${_otoha_session_filename}")
    else()
      message(FATAL_ERROR "未找到 ${_otoha_session_filename} 且系统无 cargo；请先运行 cargo build --release -p otoha-session 或通过 -DOTOHA_SESSION_LIB 指定路径")
    endif()
  endif()

  target_link_libraries(otoha_common PUBLIC "${_otoha_session_resolved}")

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
    target_link_libraries(otoha_common PUBLIC advapi32 bcrypt ntdll userenv ws2_32)
    if(MSVC)
      target_compile_options(otoha_common PRIVATE /utf-8)
    endif()
  else()
    target_link_libraries(otoha_common PUBLIC ${CMAKE_DL_LIBS} pthread m)
  endif()
endif()
