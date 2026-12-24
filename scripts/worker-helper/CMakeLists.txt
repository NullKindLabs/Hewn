# Optional warm local speech helper target added to the pinned whisper.cpp build tree.
# It links the same static whisper/ggml libraries and decode defaults as whisper-cli.
set(TARGET hewn-whisper-helper)
add_executable(${TARGET} hewn-whisper-helper.cpp)

include(DefaultTargetOptions)

target_include_directories(${TARGET} PRIVATE
    ${CMAKE_CURRENT_SOURCE_DIR}/..
    ${CMAKE_CURRENT_SOURCE_DIR}/../../include
)

target_link_libraries(${TARGET} PRIVATE whisper Threads::Threads)

set_target_properties(${TARGET} PROPERTIES
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin"
)
