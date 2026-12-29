import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val ndkUsed = "28.2.13676358"
val lowest = 26
// Many TV boxes, such as the Mi Box, are 32-bit. x86_64 is for the emulator.
val processors = mapOf("arm64-v8a" to "aarch64-linux-android", "armeabi-v7a" to "armv7-linux-androideabi", "x86_64" to "x86_64-linux-android")

fun properties(name: String) = Properties().apply {
    rootProject.file(name).takeIf { it.exists() }?.inputStream()?.use(::load)
}

val signing = properties("keystore.properties")
val abis = (findProperty("kplayer.abis") as String? ?: "arm64-v8a,armeabi-v7a").split(",")

android {
    testOptions.unitTests.isIncludeAndroidResources = true
    // -Pkplayer.pictures=folder: the tests of the screens also leave pictures there.
    // -Pkplayer.smb=address|name|password with -Pkplayer.smb.folder: one test reads from that server too.
    testOptions.unitTests.all { test ->
        for (name in listOf("kplayer.pictures", "kplayer.smb", "kplayer.smb.folder", "kplayer.smb.guest")) findProperty(name)?.let { test.systemProperty(name, it) }
    }
    namespace = "app.kplayer"
    compileSdk { version = release(37) }
    ndkVersion = ndkUsed

    defaultConfig {
        applicationId = "app.kplayer"
        minSdk = lowest
        targetSdk = 36
        versionCode = 15
        versionName = "0.8.1"
        ndk { abiFilters += abis }
    }

    signingConfigs {
        if (signing.containsKey("storeFile")) create("own") {
            storeFile = file(signing.getProperty("storeFile"))
            storePassword = signing.getProperty("storePassword")
            keyAlias = signing.getProperty("keyAlias")
            keyPassword = signing.getProperty("keyPassword")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("own") ?: signingConfigs.getByName("debug")
        }
    }

    buildFeatures { compose = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

/** Builds crates/kplayer-android for each processor. Cargo itself knows what has changed. */
abstract class CargoBuild @Inject constructor(private val exec: ExecOperations, private val files: FileSystemOperations) : DefaultTask() {
    @get:Input abstract val targets: MapProperty<String, String>
    @get:Input abstract val api: Property<Int>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val sdk: DirectoryProperty
    @get:Input abstract val ndk: Property<String>
    @get:Internal abstract val cargoOut: DirectoryProperty
    @get:OutputDirectory abstract val output: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        val windows = System.getProperty("os.name").startsWith("Windows")
        val host = if (windows) "windows-x86_64" else if (System.getProperty("os.name").startsWith("Mac")) "darwin-x86_64" else "linux-x86_64"
        val bin = sdk.get().asFile.resolve("ndk/${ndk.get()}/toolchains/llvm/prebuilt/$host/bin")
        for ((abi, target) in targets.get()) {
            val clang = bin.resolve("${target.replace("armv7-", "armv7a-")}${api.get()}-clang${if (windows) ".cmd" else ""}").path
            val name = target.replace('-', '_')
            exec.exec {
                workingDir = workspace.get().asFile
                environment("CC_$name", clang)
                environment("AR_$name", bin.resolve(if (windows) "llvm-ar.exe" else "llvm-ar").path)
                environment("CARGO_TARGET_${name.uppercase()}_LINKER", clang)
                environment("CARGO_TARGET_DIR", cargoOut.get().asFile.path)
                commandLine("cargo", "build", "--release", "--locked", "-p", "kplayer-android", "--target", target)
            }
            files.copy {
                from(cargoOut.get().file("$target/release/libkplayer_android.so"))
                into(output.get().dir(abi))
            }
        }
    }
}

val cargo = tasks.register<CargoBuild>("cargoBuild") {
    targets = processors.filterKeys { it in abis }
    api = lowest
    ndk = ndkUsed
    workspace = rootProject.layout.projectDirectory.dir("..")
    sdk = androidComponents.sdkComponents.sdkDirectory
    cargoOut = layout.buildDirectory.dir("cargo")
}

/** The scripts for the pages of the sites that are the same as on the desktop. */
abstract class SharedScripts @Inject constructor(private val files: FileSystemOperations) : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.NAME_ONLY) abstract val scripts: ConfigurableFileCollection
    @get:OutputDirectory abstract val output: DirectoryProperty

    @TaskAction
    fun copy() {
        files.sync {
            from(scripts)
            into(output)
        }
    }
}

val scripts = tasks.register<SharedScripts>("sharedScripts") {
    val source = rootProject.layout.projectDirectory.dir("../crates/kplayer-desktop/src")
    scripts.from(source.file("sites.js"), source.file("search_ertflix.js"))
}

androidComponents.onVariants {
    it.sources.jniLibs?.addGeneratedSourceDirectory(cargo, CargoBuild::output)
    it.sources.assets?.addGeneratedSourceDirectory(scripts, SharedScripts::output)
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.02.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.12.4")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.webkit:webkit:1.15.0")
    implementation("dev.jdtech.mpv:libmpv:1.1.0")
    // Folders of the network. Has nothing to do with the servers of the library.
    implementation("eu.agno3.jcifs:jcifs-ng:2.1.10")
    // Must fit the crate of the same name in Cargo.lock.
    implementation("org.rustls:rustls-platform-verifier:0.2.0")
    testImplementation(platform("androidx.compose:compose-bom:2026.02.01"))
    testImplementation("androidx.compose.ui:ui-test-junit4")
    testImplementation("org.robolectric:robolectric:4.16")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    testImplementation("junit:junit:4.13.2")
}
