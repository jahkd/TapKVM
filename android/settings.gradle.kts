// TapKVM for Android: the Kotlin and Compose app (D166). scripts/build-android.sh
// runs Gradle with the Rust engine built first; see docs/ANDROID.md.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "tapkvm-android"
include(":app")
