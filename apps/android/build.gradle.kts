plugins {
    alias(libs.plugins.android.application) apply false
    // Not applied: AGP compiles Kotlin itself. Listing it pins the Kotlin
    // Gradle plugin to the version the Compose and serialization plugins use.
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.serialization) apply false
}
