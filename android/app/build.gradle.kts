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
        versionCode = 1
        versionName = "0.1.0"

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
        release {
            // Small-size goal: shrink both code and resources. Any future
            // native dependency must also be 16 KB page-size aligned
            // (Play requirement for targetSdk 35+); this app ships none.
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
}
