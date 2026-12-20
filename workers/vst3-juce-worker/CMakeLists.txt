cmake_minimum_required(VERSION 3.22)
project(vst3-juce-worker VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

include(FetchContent)

FetchContent_Declare(
    JUCE
    URL https://codeload.github.com/juce-framework/JUCE/zip/refs/tags/8.0.6
    DOWNLOAD_NAME 8.0.6.zip
    URL_HASH SHA256=89e32f3d989d43e87bec3bac82bb6ea19e58d96b14853c41a8151071598ba613
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE
    SOURCE_SUBDIR humhum-no-autoconfigure
)

FetchContent_MakeAvailable(JUCE)

FetchContent_Declare(
    minhook
    URL https://codeload.github.com/TsudaKageyu/minhook/zip/refs/tags/v1.3.4
    URL_HASH SHA256=172708123daa0c98d20d3a980b16a50be14af243dc95dee6f79c24193ad010e4
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE
)
FetchContent_MakeAvailable(minhook)

# Patch a build-local copy so user-provided FetchContent sources stay pristine.
find_package(Git REQUIRED)
set(HUMHUM_PATCHED_JUCE "${CMAKE_CURRENT_BINARY_DIR}/humhum-juce-8.0.6")
set(HUMHUM_JUCE_PATCHES
    "${CMAKE_CURRENT_SOURCE_DIR}/cmake/juce-vst3-class-id.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/cmake/juce-vst3-automation.patch")
set(HUMHUM_JUCE_PATCH_HASH "")
foreach(PATCH IN LISTS HUMHUM_JUCE_PATCHES)
    file(SHA256 "${PATCH}" PATCH_HASH)
    string(APPEND HUMHUM_JUCE_PATCH_HASH "${PATCH_HASH}")
endforeach()
set(HUMHUM_JUCE_PATCH_STAMP "${HUMHUM_PATCHED_JUCE}/humhum-patch.txt")
set(HUMHUM_JUCE_PREVIOUS_PATCH "")
if(EXISTS "${HUMHUM_JUCE_PATCH_STAMP}")
    file(READ "${HUMHUM_JUCE_PATCH_STAMP}" HUMHUM_JUCE_PREVIOUS_PATCH)
endif()
set(HUMHUM_JUCE_SOURCE_STAMP "${juce_SOURCE_DIR}
${HUMHUM_JUCE_PATCH_HASH}")
if(NOT HUMHUM_JUCE_PREVIOUS_PATCH STREQUAL HUMHUM_JUCE_SOURCE_STAMP)
    file(COPY "${juce_SOURCE_DIR}/" DESTINATION "${HUMHUM_PATCHED_JUCE}")
    foreach(PATCH IN LISTS HUMHUM_JUCE_PATCHES)
        execute_process(
            COMMAND "${CMAKE_COMMAND}" -E env "GIT_CEILING_DIRECTORIES=${CMAKE_CURRENT_BINARY_DIR}"
                    "${GIT_EXECUTABLE}" apply "${PATCH}"
            WORKING_DIRECTORY "${HUMHUM_PATCHED_JUCE}"
            COMMAND_ERROR_IS_FATAL ANY
        )
    endforeach()
    file(WRITE "${HUMHUM_JUCE_PATCH_STAMP}" "${HUMHUM_JUCE_SOURCE_STAMP}")
endif()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${HUMHUM_JUCE_PATCHES})
add_subdirectory("${HUMHUM_PATCHED_JUCE}" "${juce_BINARY_DIR}")

juce_add_gui_app(vst3-juce-worker
    PRODUCT_NAME "humhum VST3 Worker"
    COMPANY_NAME "humhum"
)
set_target_properties(vst3-juce-worker PROPERTIES OUTPUT_NAME "vst3-juce-worker")

target_sources(vst3-juce-worker PRIVATE
    src/main.cpp
    src/scoped_file_view.cpp
    src/scoped_file_view.hpp
    src/editor_file.cpp
    src/editor_file.hpp
    src/plugin_rack.cpp
    src/plugin_rack.hpp
    src/shm_layout.hpp
)

target_compile_features(vst3-juce-worker PRIVATE cxx_std_20)
target_include_directories(vst3-juce-worker PRIVATE
    "${HUMHUM_PATCHED_JUCE}/modules/juce_audio_processors/format_types/VST3_SDK"
)

target_compile_definitions(vst3-juce-worker PRIVATE
    JUCE_PLUGINHOST_VST3=1
    JUCE_PLUGINHOST_LADSPA=0
    JUCE_PLUGINHOST_AU=0
    JUCE_PLUGINHOST_LV2=0
    JUCE_WEB_BROWSER=0
    JUCE_USE_CURL=0
    JUCE_DISPLAY_SPLASH_SCREEN=0
    JUCE_REPORT_APP_USAGE=0
    JUCE_MODAL_LOOPS_PERMITTED=1
    NOMINMAX
    WIN32_LEAN_AND_MEAN
)

target_link_libraries(vst3-juce-worker PRIVATE
    avrt
    minhook
    juce::juce_audio_processors
    juce::juce_audio_basics
    juce::juce_gui_basics
    juce::juce_gui_extra
    juce::juce_events
    juce::juce_core
    juce::juce_recommended_config_flags
    juce::juce_recommended_warning_flags
)

install(TARGETS vst3-juce-worker RUNTIME DESTINATION . COMPONENT HumHumPortable)
install(FILES LICENSE-AGPL DESTINATION licenses COMPONENT HumHumPortable)
install(FILES LICENSE DESTINATION licenses RENAME vst3-juce-worker.txt COMPONENT HumHumPortable)
install(FILES "${juce_SOURCE_DIR}/LICENSE.md" DESTINATION licenses RENAME JUCE.md COMPONENT HumHumPortable)
install(FILES "${minhook_SOURCE_DIR}/LICENSE.txt" DESTINATION licenses RENAME MinHook.txt COMPONENT HumHumPortable)

# A local VST3 fixture for bus discovery and independent stereo routing. It is never installed.
juce_add_plugin(HumHumBusProbe
    COMPANY_NAME humhum
    BUNDLE_ID dev.humhum.test.busprobe
    PLUGIN_MANUFACTURER_CODE HmHm
    PLUGIN_CODE HmBp
    FORMATS VST3
    PRODUCT_NAME "HumHum Bus Probe"
    COPY_PLUGIN_AFTER_BUILD FALSE)
target_sources(HumHumBusProbe PRIVATE test/bus_probe.cpp)
target_compile_definitions(HumHumBusProbe PUBLIC
    JUCE_WEB_BROWSER=0 JUCE_USE_CURL=0 JUCE_VST3_CAN_REPLACE_VST2=0)
target_link_libraries(HumHumBusProbe PRIVATE juce::juce_audio_processors)
