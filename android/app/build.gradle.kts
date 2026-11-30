import java.io.File

plugins {
    id("com.android.application")
}

val workspaceRoot: File = rootProject.projectDir.parentFile
val jniLibsOutDir: File = layout.projectDirectory.dir("src/main/jniLibs").asFile

android {
    namespace = "id.duitku.app"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "id.duitku.app"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
        }
        release {
            isMinifyEnabled = false
            // Sign with debug key by default when no production keystore is configured so APK installs directly
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    packaging {
        jniLibs {
            // Compress libduitku_app.so inside APK so file size stays ~8-14 MB (< 20 MB limit)
            useLegacyPackaging = true
        }
    }
}

fun stripArm64So(ndkDir: File) {
    val soFile = File(jniLibsOutDir, "arm64-v8a/libduitku_app.so")
    val llvmStrip = File(ndkDir, "toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip")
    if (soFile.exists() && llvmStrip.exists()) {
        ProcessBuilder(llvmStrip.absolutePath, "--strip-all", soFile.absolutePath)
            .inheritIO()
            .start()
            .waitFor()
    }
}

tasks.register<Exec>("cargoNdkDebug") {
    workingDir = workspaceRoot
    val ndkDir = android.ndkDirectory
    environment("ANDROID_HOME", android.sdkDirectory.absolutePath)
    environment("ANDROID_NDK_ROOT", ndkDir.absolutePath)
    environment("ANDROID_JAR", File(android.sdkDirectory, "platforms/android-36/android.jar").absolutePath)
    commandLine(
        "cargo", "ndk",
        "-t", "arm64-v8a",
        "-o", jniLibsOutDir.absolutePath,
        "build",
        "-p", "duitku-app",
        "--lib"
    )
    doLast {
        stripArm64So(ndkDir)
    }
}

tasks.register<Exec>("cargoNdkRelease") {
    workingDir = workspaceRoot
    val ndkDir = android.ndkDirectory
    environment("ANDROID_HOME", android.sdkDirectory.absolutePath)
    environment("ANDROID_NDK_ROOT", ndkDir.absolutePath)
    environment("ANDROID_JAR", File(android.sdkDirectory, "platforms/android-36/android.jar").absolutePath)
    commandLine(
        "cargo", "ndk",
        "-t", "arm64-v8a",
        "-o", jniLibsOutDir.absolutePath,
        "build",
        "-p", "duitku-app",
        "--lib",
        "--release"
    )
    doLast {
        stripArm64So(ndkDir)
    }
}

tasks.matching { it.name == "mergeDebugJniLibFolders" }.configureEach {
    dependsOn("cargoNdkDebug")
}

tasks.matching { it.name == "mergeReleaseJniLibFolders" }.configureEach {
    dependsOn("cargoNdkRelease")
}
