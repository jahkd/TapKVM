plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.compose) apply false
}

// Build output lives outside the project, as for cargo (D105): $TAPKVM_CACHE/android-build.
val cache = providers.environmentVariable("TAPKVM_CACHE").orNull ?: "${System.getProperty("user.home")}/.cache/tapkvm"
allprojects {
    layout.buildDirectory.set(file("$cache/android-build/${project.name}"))
}
