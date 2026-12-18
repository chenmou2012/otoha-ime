cmake_minimum_required(VERSION 3.18)
project(fcitx5-otoha-ui VERSION 0.5.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

include(GNUInstallDirs)
enable_testing()

find_package(Fcitx5Core 5.1 REQUIRED)
find_package(Fcitx5ModuleWayland QUIET)
find_package(Fcitx5ModuleXCB QUIET)
find_package(Fcitx5ModuleNotificationItem QUIET)
find_package(PkgConfig REQUIRED)

# 定位或按需编译纯 Rust 渲染与动效静态库 crates/otoha-ui-renderer
set(_otoha_repo_root "${CMAKE_CURRENT_SOURCE_DIR}/../..")
set(_otoha_ui_lib_name "libotoha_ui_renderer.a")

if(DEFINED OTOHA_UI_RENDERER_LIB AND EXISTS "${OTOHA_UI_RENDERER_LIB}")
    set(_otoha_ui_lib_resolved "${OTOHA_UI_RENDERER_LIB}")
elseif(EXISTS "${_otoha_repo_root}/target/release/${_otoha_ui_lib_name}")
    set(_otoha_ui_lib_resolved "${_otoha_repo_root}/target/release/${_otoha_ui_lib_name}")
elseif(EXISTS "${_otoha_repo_root}/target/debug/${_otoha_ui_lib_name}")
    set(_otoha_ui_lib_resolved "${_otoha_repo_root}/target/debug/${_otoha_ui_lib_name}")
else()
    find_program(_otoha_cargo_bin cargo)
    if(_otoha_cargo_bin)
        message(STATUS "未发现预编译 ${_otoha_ui_lib_name}，正在调用 cargo 构建 otoha-ui-renderer...")
        execute_process(
            COMMAND "${_otoha_cargo_bin}" build --release -p otoha-ui-renderer
            WORKING_DIRECTORY "${_otoha_repo_root}"
            RESULT_VARIABLE _otoha_cargo_rc
        )
        if(NOT _otoha_cargo_rc EQUAL 0)
            message(FATAL_ERROR "自动构建 crates/otoha-ui-renderer 失败（退出码 ${_otoha_cargo_rc}）")
        endif()
        set(_otoha_ui_lib_resolved "${_otoha_repo_root}/target/release/${_otoha_ui_lib_name}")
    else()
        message(FATAL_ERROR "未找到 ${_otoha_ui_lib_name} 且系统无 cargo；请先运行 cargo build --release -p otoha-ui-renderer")
    endif()
endif()

set(_otoha_ui_sources
    src/otoha_ui.cpp
)
set(_otoha_ui_libs
    Fcitx5::Core
    "${_otoha_ui_lib_resolved}"
    ${CMAKE_DL_LIBS}
    pthread
    m
)
set(_otoha_ui_defs)
set(_otoha_ui_includes
    "${CMAKE_CURRENT_SOURCE_DIR}/src"
    "${_otoha_repo_root}/crates/otoha-ui-renderer/include"
    "${CMAKE_CURRENT_BINARY_DIR}/protocols"
)

# 可选 Wayland 后端（KDE Plasma Wayland zwp_input_panel_v1 + fractional-scale + viewporter）
pkg_check_modules(WAYLAND_CLIENT QUIET IMPORTED_TARGET wayland-client)
find_program(WAYLAND_SCANNER_BIN wayland-scanner)

if(Fcitx5ModuleWayland_FOUND AND WAYLAND_CLIENT_FOUND AND WAYLAND_SCANNER_BIN)
    file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/protocols")
    set(_wl_protos
        input-method-unstable-v1
        viewporter
        fractional-scale-v1
    )
    foreach(_proto IN LISTS _wl_protos)
        set(_xml "${CMAKE_CURRENT_SOURCE_DIR}/protocols/${_proto}.xml")
        set(_hdr "${CMAKE_CURRENT_BINARY_DIR}/protocols/${_proto}-client-protocol.h")
        set(_src "${CMAKE_CURRENT_BINARY_DIR}/protocols/${_proto}-protocol.c")
        add_custom_command(
            OUTPUT "${_hdr}"
            COMMAND "${WAYLAND_SCANNER_BIN}" client-header "${_xml}" "${_hdr}"
            DEPENDS "${_xml}"
            COMMENT "Generating Wayland client header for ${_proto}"
        )
        add_custom_command(
            OUTPUT "${_src}"
            COMMAND "${WAYLAND_SCANNER_BIN}" private-code "${_xml}" "${_src}"
            DEPENDS "${_xml}"
            COMMENT "Generating Wayland protocol glue for ${_proto}"
        )
        list(APPEND _otoha_ui_sources "${_src}" "${_hdr}")
    endforeach()

    list(APPEND _otoha_ui_sources src/wayland_backend.cpp)
    list(APPEND _otoha_ui_libs Fcitx5::Module::Wayland PkgConfig::WAYLAND_CLIENT)
    list(APPEND _otoha_ui_defs OTOHA_UI_ENABLE_WAYLAND=1)
endif()

# 可选 XCB 32-bit ARGB 后端（X11 与 XWayland）
pkg_check_modules(XCB_DEPS QUIET IMPORTED_TARGET xcb xcb-ewmh xcb-icccm)
if(Fcitx5ModuleXCB_FOUND AND XCB_DEPS_FOUND)
    list(APPEND _otoha_ui_sources src/xcb_backend.cpp)
    list(APPEND _otoha_ui_libs Fcitx5::Module::XCB PkgConfig::XCB_DEPS)
    list(APPEND _otoha_ui_defs OTOHA_UI_ENABLE_XCB=1 FCITX_XCB_EWMH=1)
endif()

# 可选系统托盘托管（NotificationItem）
if(Fcitx5ModuleNotificationItem_FOUND)
    list(APPEND _otoha_ui_libs Fcitx5::Module::NotificationItem)
    list(APPEND _otoha_ui_defs OTOHA_UI_ENABLE_NOTIFICATIONITEM=1)
endif()

add_library(otohaui MODULE ${_otoha_ui_sources})
set_target_properties(otohaui PROPERTIES
    PREFIX "lib"
    OUTPUT_NAME "otohaui"
    CXX_VISIBILITY_PRESET hidden
    C_VISIBILITY_PRESET hidden
    VISIBILITY_INLINES_HIDDEN ON
)
target_include_directories(otohaui PRIVATE ${_otoha_ui_includes})
target_compile_definitions(otohaui PRIVATE ${_otoha_ui_defs})
target_link_libraries(otohaui PRIVATE ${_otoha_ui_libs} ${CMAKE_DL_LIBS})

if(NOT APPLE AND NOT WIN32)
    target_link_options(otohaui PRIVATE
        -Wl,--gc-sections
        -Wl,--exclude-libs,ALL
        $<$<CONFIG:Release>:-Wl,--strip-debug>
    )
endif()

install(TARGETS otohaui DESTINATION "${CMAKE_INSTALL_LIBDIR}/fcitx5")
install(FILES otohaui-addon.conf
    DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/addon"
    RENAME otohaui.conf
)

option(BUILD_TESTING "构建无头 Fcitx5 UI 插件冒烟测试" ON)
if(BUILD_TESTING)
    add_executable(test_otoha_ui_ffi src/test_otoha_ui_ffi.cpp)
    target_include_directories(test_otoha_ui_ffi PRIVATE
        "${_otoha_repo_root}/crates/otoha-ui-renderer/include"
    )
    target_link_libraries(test_otoha_ui_ffi PRIVATE
        "${_otoha_ui_lib_resolved}"
        ${CMAKE_DL_LIBS}
        pthread
        m
    )
    add_test(NAME test_otoha_ui_ffi COMMAND test_otoha_ui_ffi)
endif()
