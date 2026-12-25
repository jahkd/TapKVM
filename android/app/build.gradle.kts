// The app's version, its native libraries and the output folder come from
// scripts/build-android.sh (-Ptapkvm.*), which reads the workspace's Cargo.toml.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

fun prop(name: String, default: String) = providers.gradleProperty(name).getOrElse(default)

// The GitHub repository for the links of About, as android/build.rs reads it for the update check.
val projectRepo = providers.environmentVariable("TAPKVM_REPO").orElse(
    providers.fileContents(rootProject.layout.projectDirectory.file("../packaging/project.env")).asText.map { t ->
        t.lineSequence().firstOrNull { it.startsWith("PROJECT_REPO=") }?.substringAfter('=')?.trim()?.trim('"').orEmpty()
    },
)

android {
    namespace = "org.tapkvm.android"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    defaultConfig {
        applicationId = "org.tapkvm.android"
        minSdk = 33
        targetSdk = 37
        versionCode = prop("tapkvm.code", "1").toInt()
        versionName = prop("tapkvm.version", "0.0.0")
        resValue("string", "project_repo", projectRepo.getOrElse("").trim())
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    flavorDimensions += "variant"
    productFlavors {
        create("prod") {
            dimension = "variant"
            resValue("string", "app_name", "TapKVM")
        }
        create("dev") {
            dimension = "variant"
            applicationIdSuffix = ".dev"
            resValue("string", "app_name", "TapKVM dev")
        }
    }
    buildTypes {
        debug {
            // The screen tests install and remove an app of their own, never the dev app
            // that somebody uses, with its saved boxes.
            applicationIdSuffix = ".uitest"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Signed afterwards by scripts/build-android.sh (apksigner), with the release key or the test key.
            signingConfig = null
        }
    }
    sourceSets {
        getByName("prod").jniLibs.directories.add(prop("tapkvm.jni.prod", "build/jni/prod"))
        getByName("dev").jniLibs.directories.add(prop("tapkvm.jni.dev", "build/jni/dev"))
        // The fake engine, for the JVM tests and the screen tests on a phone.
        getByName("test").kotlin.directories.add("src/sharedTest/kotlin")
        getByName("androidTest").kotlin.directories.add("src/sharedTest/kotlin")
    }
    buildFeatures {
        compose = true
        resValues = true
        buildConfig = false
    }
    packaging {
        jniLibs.useLegacyPackaging = false
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
    lint {
        warningsAsErrors = false
        abortOnError = true
    }
}

kotlin {
    compilerOptions {
        // Warnings fail the build, as clippy's do for the engine.
        allWarningsAsErrors = true
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.material3)
    implementation(libs.compose.material3.window)
    implementation(libs.compose.icons)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.core)
    testImplementation(libs.junit)
    testImplementation(libs.json)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.test.runner)
    androidTestImplementation(libs.test.junit)
    debugImplementation(libs.compose.ui.test.manifest)
}
