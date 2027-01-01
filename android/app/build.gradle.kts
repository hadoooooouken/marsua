import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

val localProps = Properties().apply {
    val file = rootProject.file("local.properties")
    if (file.exists()) {
        file.inputStream().use { load(it) }
    }
}

fun secretProp(name: String): String? =
    System.getenv(name)?.takeIf { it.isNotBlank() }
        ?: localProps.getProperty(name)?.takeIf { it.isNotBlank() }

val ksPath = secretProp("MARS_KEYSTORE_PATH")
val ksPassword = secretProp("MARS_KEYSTORE_PASSWORD")
val ksAlias = secretProp("MARS_KEY_ALIAS")
val ksKeyPassword = secretProp("MARS_KEY_PASSWORD")
val hasReleaseSigning = ksPath != null && ksPassword != null && ksAlias != null && ksKeyPassword != null && file(ksPath).exists()

android {
    namespace = "ua.marsua.app"
    compileSdk = 37

    defaultConfig {
        applicationId = "ua.marsua.app"
        minSdk = 26
        targetSdk = 37
        versionCode = 4
        versionName = "0.2.2"
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = file(ksPath!!)
                storePassword = ksPassword
                keyAlias = ksAlias
                keyPassword = ksKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

val copyReleaseApkAsMarsua = tasks.register<Copy>("copyReleaseApkAsMarsua") {
    val srcDir = layout.buildDirectory.dir("outputs/apk/release")
    val dstDir = rootProject.layout.projectDirectory.dir("release")
    dependsOn("packageRelease")
    from(srcDir) {
        include("app-release.apk", "app-release-unsigned.apk")
    }
    into(dstDir)
    rename { "marsua.apk" }
}

tasks.matching { it.name == "assembleRelease" }.configureEach {
    finalizedBy(copyReleaseApkAsMarsua)
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.kotlinx.coroutines.android)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    debugImplementation(libs.androidx.compose.ui.tooling)

    testImplementation(libs.junit)
    testImplementation(libs.org.json)
}
