plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val hasLlamaCpp = file("src/main/cpp/llama.cpp/CMakeLists.txt").exists()

android {
    namespace = "org.pith.android"
    compileSdk = 35
    buildToolsVersion = "35.0.0"

    defaultConfig {
        applicationId = "org.pith.android"
        minSdk = 30
        targetSdk = 35
        versionCode = 3
        versionName = "0.2.0"
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
        if (hasLlamaCpp) {
            externalNativeBuild {
                cmake {
                    cppFlags("-std=c++17", "-O3", "-DNDEBUG")
                    arguments("-DANDROID_STL=c++_shared")
                }
            }
        }
    }

    if (hasLlamaCpp) {
        externalNativeBuild {
            cmake {
                path = file("src/main/cpp/CMakeLists.txt")
                version = "3.22.1"
            }
        }
    }

    // Release signing strictly reads credentials from environment variables /
    // GitHub Actions Secrets so no private keystore or password is ever committed.
    val ksPath = System.getenv("PITH_KEYSTORE_PATH") ?: System.getenv("SIGNING_STORE_FILE")
    val ksPass = System.getenv("PITH_KEYSTORE_PASSWORD") ?: System.getenv("SIGNING_STORE_PASSWORD")
    val keyAliasEnv = System.getenv("PITH_KEY_ALIAS") ?: System.getenv("SIGNING_KEY_ALIAS")
    val keyPassEnv = System.getenv("PITH_KEY_PASSWORD") ?: System.getenv("SIGNING_KEY_PASSWORD")
    val hasReleaseSigning = !ksPath.isNullOrBlank() &&
        !ksPass.isNullOrBlank() &&
        !keyAliasEnv.isNullOrBlank() &&
        !keyPassEnv.isNullOrBlank() &&
        file(ksPath).exists()

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = file(ksPath!!)
                storePassword = ksPass
                keyAlias = keyAliasEnv
                keyPassword = keyPassEnv
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    buildFeatures {
        compose = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2024.09.03")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.activity:activity-compose:1.9.2")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("com.google.zxing:core:3.5.3")
    testImplementation("junit:junit:4.13.2")
}
