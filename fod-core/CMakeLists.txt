cmake_minimum_required(VERSION 3.20)
project(vision_stream_service VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

# ------------------------------------------------------------------------------
# Feature options (AUTO-detected when OFF/ON not explicitly forced)
# ------------------------------------------------------------------------------
option(VISION_ENABLE_ARENA_SDK    "Enable LUCID Arena C++ SDK camera backend" OFF)
option(VISION_ENABLE_TENSORRT     "Enable NVIDIA TensorRT inference backend"  OFF)
option(VISION_ENABLE_ONNXRUNTIME  "Enable ONNX Runtime inference backend"     OFF)
option(VISION_ENABLE_GRPC         "Enable gRPC server/client streaming"       OFF)
option(VISION_ENABLE_OPENCV       "Enable OpenCV image preprocessing"         ON)
option(VISION_BUILD_TESTS         "Build unit and mock pipeline tests"        ON)

# Optional SDK root hints
set(ARENA_SDK_ROOT "" CACHE PATH "Path to LUCID Arena SDK installation root")
set(ONNXRUNTIME_ROOT "" CACHE PATH "Path to ONNX Runtime installation root")
set(TENSORRT_ROOT "" CACHE PATH "Path to TensorRT installation root")

find_package(Threads REQUIRED)
find_package(yaml-cpp REQUIRED)

if(VISION_ENABLE_OPENCV)
    find_package(OpenCV QUIET COMPONENTS core imgproc imgcodecs dnn)
    if(OpenCV_FOUND)
        message(STATUS "OpenCV found: ${OpenCV_VERSION}")
    else()
        message(WARNING "OpenCV not found; falling back to pure-C++ preprocessor")
        set(VISION_ENABLE_OPENCV OFF)
    endif()
endif()

if(VISION_ENABLE_GRPC)
    find_package(Protobuf REQUIRED)
    find_package(gRPC CONFIG QUIET)
    if(NOT gRPC_FOUND)
        find_package(PkgConfig REQUIRED)
        pkg_check_modules(GRPC REQUIRED grpc++)
        find_program(GRPC_CPP_PLUGIN grpc_cpp_plugin REQUIRED)
    endif()
endif()

# ------------------------------------------------------------------------------
# Protobuf / gRPC codegen (when VISION_ENABLE_GRPC=ON)
# ------------------------------------------------------------------------------
set(PROTO_GEN_DIR "${CMAKE_CURRENT_BINARY_DIR}/generated")
file(MAKE_DIRECTORY "${PROTO_GEN_DIR}")

set(PROTO_SRCS "")
set(PROTO_HDRS "")

if(VISION_ENABLE_GRPC)
    set(VISION_PROTO "${CMAKE_CURRENT_SOURCE_DIR}/proto/vision_stream.proto")
    set(VISION_PB_CC "${PROTO_GEN_DIR}/vision_stream.pb.cc")
    set(VISION_PB_H  "${PROTO_GEN_DIR}/vision_stream.pb.h")
    set(VISION_GRPC_CC "${PROTO_GEN_DIR}/vision_stream.grpc.pb.cc")
    set(VISION_GRPC_H  "${PROTO_GEN_DIR}/vision_stream.grpc.pb.h")

    if(TARGET gRPC::grpc_cpp_plugin)
        set(GRPC_PLUGIN_BIN $<TARGET_FILE:gRPC::grpc_cpp_plugin>)
    else()
        set(GRPC_PLUGIN_BIN ${GRPC_CPP_PLUGIN})
    endif()

    add_custom_command(
        OUTPUT "${VISION_PB_CC}" "${VISION_PB_H}" "${VISION_GRPC_CC}" "${VISION_GRPC_H}"
        COMMAND protobuf::protoc
        ARGS --grpc_out="${PROTO_GEN_DIR}"
             --cpp_out="${PROTO_GEN_DIR}"
             -I "${CMAKE_CURRENT_SOURCE_DIR}/proto"
             --plugin=protoc-gen-grpc="${GRPC_PLUGIN_BIN}"
             "${VISION_PROTO}"
        DEPENDS "${VISION_PROTO}"
        COMMENT "Generating C++ protobuf/gRPC sources from vision_stream.proto"
    )
    list(APPEND PROTO_SRCS "${VISION_PB_CC}" "${VISION_GRPC_CC}")
    list(APPEND PROTO_HDRS "${VISION_PB_H}" "${VISION_GRPC_H}")
endif()

# ------------------------------------------------------------------------------
# Core library
# ------------------------------------------------------------------------------
add_library(vision_core STATIC
    src/camera_ingestor.cpp
    src/preprocessor.cpp
    src/inference_engine.cpp
    src/spatial_localizer.cpp
    src/grpc_streamer.cpp
    src/preview_streamer.cpp
    src/metrics.cpp
    ${PROTO_SRCS}
)

target_include_directories(vision_core
    PUBLIC
        "${CMAKE_CURRENT_SOURCE_DIR}/include"
        "${PROTO_GEN_DIR}"
)

target_compile_options(vision_core PRIVATE
    -Wall -Wextra -Wpedantic
)

target_link_libraries(vision_core
    PUBLIC
        Threads::Threads
        yaml-cpp
)

if(VISION_ENABLE_OPENCV AND OpenCV_FOUND)
    target_compile_definitions(vision_core PUBLIC VISION_HAS_OPENCV=1)
    target_include_directories(vision_core PUBLIC ${OpenCV_INCLUDE_DIRS})
    target_link_libraries(vision_core PUBLIC ${OpenCV_LIBS})
endif()

if(VISION_ENABLE_ARENA_SDK)
    target_compile_definitions(vision_core PUBLIC VISION_HAS_ARENA_SDK=1)
    if(ARENA_SDK_ROOT)
        target_include_directories(vision_core PUBLIC
            "${ARENA_SDK_ROOT}/include/Arena"
            "${ARENA_SDK_ROOT}/include/Save"
            "${ARENA_SDK_ROOT}/include/GenTL"
            "${ARENA_SDK_ROOT}/GenICam/library/CPP/include"
        )
        target_link_directories(vision_core PUBLIC
            "${ARENA_SDK_ROOT}/lib64"
            "${ARENA_SDK_ROOT}/GenICam/library/lib/Linux64_x64"
            "${ARENA_SDK_ROOT}/GenICam/library/CPP/lib/Linux64_x64"
        )
    endif()
    target_link_libraries(vision_core PUBLIC
        arena
        gentl
        GCBase_gcc54_v3_3_LUCID
        GenApi_gcc54_v3_3_LUCID
    )
endif()

if(VISION_ENABLE_TENSORRT)
    target_compile_definitions(vision_core PUBLIC VISION_HAS_TENSORRT=1)
    if(TENSORRT_ROOT)
        target_include_directories(vision_core PUBLIC "${TENSORRT_ROOT}/include")
        target_link_directories(vision_core PUBLIC "${TENSORRT_ROOT}/lib")
    endif()
    target_link_libraries(vision_core PUBLIC nvinfer cudart)
endif()

if(VISION_ENABLE_ONNXRUNTIME)
    target_compile_definitions(vision_core PUBLIC VISION_HAS_ONNXRUNTIME=1)
    if(ONNXRUNTIME_ROOT)
        target_include_directories(vision_core PUBLIC "${ONNXRUNTIME_ROOT}/include")
        target_link_directories(vision_core PUBLIC "${ONNXRUNTIME_ROOT}/lib")
    endif()
    target_link_libraries(vision_core PUBLIC onnxruntime)
endif()

if(VISION_ENABLE_GRPC)
    target_compile_definitions(vision_core PUBLIC VISION_HAS_GRPC=1)
    if(TARGET gRPC::grpc++)
        target_link_libraries(vision_core PUBLIC gRPC::grpc++ protobuf::libprotobuf)
    else()
        target_include_directories(vision_core PUBLIC ${GRPC_INCLUDE_DIRS})
        target_link_libraries(vision_core PUBLIC ${GRPC_LIBRARIES} protobuf::libprotobuf)
    endif()
endif()

# ------------------------------------------------------------------------------
# Executable
# ------------------------------------------------------------------------------
add_executable(vision_stream_service src/main.cpp)
target_link_libraries(vision_stream_service PRIVATE vision_core)

# ------------------------------------------------------------------------------
# Tests
# ------------------------------------------------------------------------------
if(VISION_BUILD_TESTS)
    enable_testing()

    add_executable(test_ring_buffer tests/test_ring_buffer.cpp)
    target_link_libraries(test_ring_buffer PRIVATE vision_core)
    add_test(NAME ring_buffer COMMAND test_ring_buffer)

    add_executable(test_localizer tests/test_localizer.cpp)
    target_link_libraries(test_localizer PRIVATE vision_core)
    add_test(NAME localizer COMMAND test_localizer)

    add_executable(test_pipeline_mock tests/test_pipeline_mock.cpp)
    target_link_libraries(test_pipeline_mock PRIVATE vision_core)
    add_test(NAME pipeline_mock COMMAND test_pipeline_mock)
endif()
