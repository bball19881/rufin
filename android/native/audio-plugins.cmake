include(FetchContent)

# The mobile SDK omits these plugins. Build their unchanged upstream sources. The archives
# stay in the toolchain directory, so new build directories and CI reuse them.
set(rufin_downloads "${CMAKE_CURRENT_LIST_DIR}/../.toolchains/downloads")
FetchContent_Declare(rufin_libbs2b
    URL https://downloads.sourceforge.net/project/bs2b/libbs2b/3.1.0/libbs2b-3.1.0.tar.gz
    URL_HASH SHA256=6aaafd81aae3898ee40148dd1349aab348db9bfae9767d0e66e0b07ddd4b2528
    DOWNLOAD_DIR "${rufin_downloads}"
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
FetchContent_Declare(rufin_gst_bad
    URL https://gstreamer.freedesktop.org/src/gst-plugins-bad/gst-plugins-bad-1.28.9.tar.xz
    URL_HASH SHA256=4a4e0b7bf84f868378c48f143a7ac3a98923b488a5b74f1a35ba46bc3c43f6b1
    DOWNLOAD_DIR "${rufin_downloads}"
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
FetchContent_Declare(rufin_gst_base
    URL https://gstreamer.freedesktop.org/src/gst-plugins-base/gst-plugins-base-1.28.9.tar.xz
    URL_HASH SHA256=c1fda668b520e6aef763c0eb962c032c9fe52bce322e8b00c69b4e9e847bddc1
    DOWNLOAD_DIR "${rufin_downloads}"
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE)
FetchContent_MakeAvailable(rufin_libbs2b rufin_gst_bad rufin_gst_base)

set(bs2b_include "${CMAKE_CURRENT_BINARY_DIR}/bs2b-include")
foreach(header bs2b.h bs2btypes.h bs2bversion.h)
    configure_file("${rufin_libbs2b_SOURCE_DIR}/src/${header}"
        "${bs2b_include}/bs2b/${header}" COPYONLY)
endforeach()
add_library(RufinBs2b STATIC
    "${rufin_libbs2b_SOURCE_DIR}/src/bs2b.c"
    "${rufin_gst_bad_SOURCE_DIR}/ext/bs2b/gstbs2b.c")
target_include_directories(RufinBs2b PRIVATE "${bs2b_include}")
target_link_libraries(RufinBs2b PRIVATE GStreamer::api_audio m)
# dsdconvert, which regroups DSD for a held output that takes it as DSD or as DoP.
add_library(RufinDsd STATIC
    "${rufin_gst_base_SOURCE_DIR}/gst/dsd/gstdsdconvert.c"
    "${rufin_gst_base_SOURCE_DIR}/gst/dsd/plugin.c")
target_link_libraries(RufinDsd PRIVATE GStreamer::api_audio)

foreach(plugin RufinBs2b RufinDsd)
    set_target_properties(${plugin} PROPERTIES POSITION_INDEPENDENT_CODE TRUE)
    target_compile_definitions(${plugin} PRIVATE
        GST_PLUGIN_BUILD_STATIC
        VERSION="1.28.9"
        GST_PACKAGE_ORIGIN="https://gstreamer.freedesktop.org/")
endforeach()
target_compile_definitions(RufinBs2b PRIVATE
    PACKAGE="gst-plugins-bad" GST_PACKAGE_NAME="GStreamer Bad Plug-ins")
target_compile_definitions(RufinDsd PRIVATE
    PACKAGE="gst-plugins-base" GST_PACKAGE_NAME="GStreamer Base Plug-ins")

# FindGStreamer accepts supplied component targets and generates their static registration.
add_library(GStreamer::bs2b ALIAS RufinBs2b)
set(GStreamer_bs2b_FOUND TRUE)
add_library(GStreamer::dsd ALIAS RufinDsd)
set(GStreamer_dsd_FOUND TRUE)

configure_file("${rufin_libbs2b_SOURCE_DIR}/COPYING"
    "${GSTREAMER_ASSETS_DIR}/licenses/libbs2b-3.1.0.txt" COPYONLY)
configure_file("${rufin_gst_bad_SOURCE_DIR}/COPYING"
    "${GSTREAMER_ASSETS_DIR}/licenses/gst-plugins-bad-1.28.9.txt" COPYONLY)
configure_file("${rufin_gst_base_SOURCE_DIR}/COPYING"
    "${GSTREAMER_ASSETS_DIR}/licenses/gst-plugins-base-1.28.9.txt" COPYONLY)
