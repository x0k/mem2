import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// Release signing from the environment (CI decodes the keystore secret
// to a temp file and sets these; see .github/workflows/release.yml).
// Absent locally, release falls back to the debug key for `mk ar`
// on-device testing only — never publish a debug-signed build.
val androidKeystorePath: String? = System.getenv("MEM2_ANDROID_KEYSTORE_PATH")
val androidKeyAlias: String? = System.getenv("MEM2_ANDROID_KEY_ALIAS")
val androidStorePassword: String? = System.getenv("MEM2_ANDROID_STORE_PASSWORD")
val androidKeyPassword: String? = System.getenv("MEM2_ANDROID_KEY_PASSWORD")

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

android {
    namespace = "dev.mem2.android"
    // 36 = Android 16, the lowest targetSdk Google Play accepts for new
    // apps since 31 Aug 2026. minSdk 26 (Android 8) reaches ~99% of
    // devices and needs no core-library desugaring.
    compileSdk = 36
    // Pin explicitly: AGP's default (35.0.0) is not in the read-only
    // Nix SDK from the flake, and AGP would try to download it there.
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "dev.mem2.android"
        minSdk = 26
        targetSdk = 36
        // Bump manually per release (must increase for upgrades to install);
        // versionName is kept in step by knope (see knope.toml).
        versionCode = 2
        versionName = "0.2.1"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (androidKeystorePath != null) {
            require(
                !androidKeyAlias.isNullOrBlank() &&
                    !androidStorePassword.isNullOrBlank() &&
                    !androidKeyPassword.isNullOrBlank(),
            ) {
                "MEM2_ANDROID_KEYSTORE_PATH is set but MEM2_ANDROID_KEY_ALIAS / " +
                    "MEM2_ANDROID_STORE_PASSWORD / MEM2_ANDROID_KEY_PASSWORD is missing"
            }
            create("release") {
                storeFile = file(androidKeystorePath)
                storePassword = androidStorePassword
                keyAlias = androidKeyAlias
                keyPassword = androidKeyPassword
            }
        }
    }

    buildTypes {
        // Debug installs side-by-side with the published app: a
        // different applicationId (separate data, no signature clash
        // with the release key) and a distinguishing launcher label.
        getByName("debug") {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
            resValue("string", "app_name", "mem2 debug")
        }
        release {
            // Small-size goal: shrink both code and resources. The one
            // native library (`liburlcanon.so`, built by the
            // `buildUrlcanonLibs` task below with the NDK clang) must stay
            // 16 KB page-size aligned (Play requirement for targetSdk 35+);
            // NDK r27's arm64 clang aligns LOAD segments to 16 KB by
            // default — re-check with `llvm-readelf -l` after NDK bumps.
            isMinifyEnabled = true
            isShrinkResources = true
            // Env-configured release keystore in CI; debug key otherwise
            // (local `mk ar` testing only — never publish debug-signed).
            signingConfig =
                if (androidKeystorePath != null) {
                    signingConfigs.getByName("release")
                } else {
                    signingConfigs.getByName("debug")
                }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlin {
        compilerOptions {
            jvmTarget.set(JvmTarget.JVM_17)
        }
    }
    buildFeatures {
        compose = true
    }
    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

// The `urlcanon` JNI library is built from source by
// `scripts/build-android-urlcanon.sh` (nix cross cargos / CI dtolnay cargo +
// NDK clang linkers) into `src/main/jniLibs/` — gitignored build outputs,
// rebuilt whenever the crate or the script changes. The task inherits the
// Gradle process environment (dev-shell exports in `nix develop`, runner
// env in CI); a stale daemon started elsewhere may miss
// $CARGO_<TRIPLE> / $ANDROID_HOME — `gradle --stop` fixes that.
val buildUrlcanonLibs by tasks.registering(Exec::class) {
    description = "Build liburlcanon.so per Android ABI from the urlcanon crate"
    val repoRoot = rootProject.projectDir.parentFile
    val script = repoRoot.resolve("scripts/build-android-urlcanon.sh")
    commandLine("bash", script.absolutePath)
    inputs.file(script)
    inputs.dir(repoRoot.resolve("urlcanon"))
    inputs.file(repoRoot.resolve("Cargo.lock"))
    outputs.dir(layout.projectDirectory.dir("src/main/jniLibs"))
}
tasks.configureEach {
    // AGP's jniLibs consumers are named e.g. `mergeDebugNativeLibs` and
    // `mergeDebugJniLibFolders`; both read the task's output directory.
    if (name.contains("NativeLibs") || name.contains("JniLibFolders")) {
        dependsOn(buildUrlcanonLibs)
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)

    debugImplementation(libs.androidx.compose.ui.tooling)
    testImplementation(libs.junit)
    testImplementation(libs.okhttp.mockwebserver)
    testImplementation(libs.robolectric)
    testImplementation(libs.androidx.test.core)
}
