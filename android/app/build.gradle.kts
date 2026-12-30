plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "dev.n8builds.scribe"
    compileSdk {
        version = release(37)
    }

    defaultConfig {
        applicationId = "dev.n8builds.scribe"
        minSdk = 29
        targetSdk = 36
        versionCode = 2
        versionName = "0.2.0"

        // Phones only, and every phone worth timing a speech model on is 64-bit ARM.
        ndk {
            abiFilters += "arm64-v8a"
        }

        buildConfigField("String", "SPEECH_LIBRARY", "\"sherpa-onnx ${libs.versions.sherpaOnnx.get()}\"")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    lint {
        abortOnError = true
        warningsAsErrors = true
        // New library versions appear every week; that is not a lint failure.
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
        // targetSdk stays at 36 until the app has been tried on an Android 17 phone.
        disable += "OldTargetApi"
        // Phones only on purpose (see abiFilters).
        disable += "ChromeOsAbiSupport"
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        // Robolectric needs the app's resources for the screen test.
        unitTests.isIncludeAndroidResources = true
        // The screen test writes a picture (app/build/screenshots); nothing is compared.
        unitTests.all { it.systemProperty("roborazzi.test.record", "true") }
    }
}

/**
 * The check with the real models (RealModelsTest), off unless asked for: it downloads up to 1.7 GB.
 *
 *     ./gradlew :app:testDebugUnitTest --tests '*RealModelsTest' -Pscribe.realModels=/some/folder
 *
 * It runs the app's own downloader and transcriber with the library's Linux build.
 */
val realModels = providers.gradleProperty("scribe.realModels")
if (realModels.isPresent) {
    val linuxLibrary = configurations.create("linuxLibrary")
    dependencies.add(linuxLibrary.name, libs.sherpa.onnx.linux)
    val unpack = tasks.register<Copy>("unpackLinuxLibrary") {
        from(zipTree(linuxLibrary.elements.map { it.single() }))
        include("**/*.so")
        eachFile { path = name }
        includeEmptyDirs = false
        into(layout.buildDirectory.dir("linux-library"))
    }
    tasks.withType<Test>().configureEach {
        dependsOn(unpack)
        maxHeapSize = "1g"
        testLogging.showStandardStreams = true
        outputs.upToDateWhen { false }
        systemProperty("scribe.realModels", realModels.get())
        systemProperty("java.library.path", layout.buildDirectory.dir("linux-library").get().asFile.path)
    }
}

dependencies {
    implementation(libs.sherpa.onnx.android) { artifact { type = "aar" } }
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.material3)
    implementation(libs.kotlinx.coroutines.android)

    // The screen test needs the empty test activity in the debug manifest.
    debugImplementation(libs.compose.ui.test.manifest)

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test.junit4)
}
