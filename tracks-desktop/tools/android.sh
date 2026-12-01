#!/bin/sh
# Run the Dioxus CLI for Android from crates/tracks-app, with the Java 17 that
# Android's Gradle plugin needs, without changing JAVA_HOME anywhere else.
#
#   tools/android.sh build --android            # debug APK
#   tools/android.sh serve --android            # build, install and run on a device
#   tools/android.sh bundle --android --release # release build
#
# Uses ANDROID_HOME (default ~/Android/Sdk), ANDROID_NDK_HOME (default: the newest
# NDK there) and ANDROID_JAVA_HOME (default: Java 17 from coursier).
set -e
: "${ANDROID_HOME:=$HOME/Android/Sdk}"
if [ -z "$ANDROID_NDK_HOME" ]; then
    ANDROID_NDK_HOME=$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -n 1)
fi
if [ -z "$ANDROID_JAVA_HOME" ]; then
    ANDROID_JAVA_HOME=$(cs java-home --jvm temurin:17)
fi
export ANDROID_HOME ANDROID_NDK_HOME
export JAVA_HOME="$ANDROID_JAVA_HOME"
PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
export PATH
cd "$(dirname "$0")/../crates/tracks-app"
exec dx "$@"
