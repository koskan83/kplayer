import java.util.Properties

plugins {
    id("com.android.application") version "9.2.1" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.3.20" apply false
}

// Build output can stay outside a synchronised folder: kplayer.build.dir in local.properties.
val local = Properties().apply { rootProject.file("local.properties").takeIf { it.exists() }?.inputStream()?.use(::load) }
local.getProperty("kplayer.build.dir")?.let { dir ->
    allprojects { layout.buildDirectory = File(dir, if (this == rootProject) "root" else name) }
}
