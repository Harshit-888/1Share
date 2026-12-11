import com.android.build.api.variant.AndroidComponentsExtension
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputDirectory
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.Optional
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations
import java.io.File
import java.util.Properties
import javax.inject.Inject

plugins {
    id("com.android.application") version "9.5.3"
}

abstract class CargoNdkTask : DefaultTask() {
    @get:Inject
    abstract val execOps: ExecOperations

    @get:InputDirectory
    abstract val rustSrcDir: DirectoryProperty

    @get:InputDirectory
    abstract val rustAssetsDir: DirectoryProperty

    @get:InputDirectory
    abstract val rustVendorDir: DirectoryProperty

    @get:InputFile
    abstract val cargoToml: RegularFileProperty

    @get:InputFile
    abstract val cargoLock: RegularFileProperty

    @get:Input
    abstract val abis: ListProperty<String>

    @get:Input
    abstract val releaseBuild: Property<Boolean>

    @get:Optional
    @get:Input
    abstract val ndkPath: Property<String>

    @get:OutputDirectory
    abstract val outputDirectory: DirectoryProperty

    @TaskAction
    fun buildNative() {
        val ndk = ndkPath.orNull?.takeIf { File(it).isDirectory }
            ?: throw GradleException("Android NDK not found. Set ANDROID_NDK_HOME or ndk.dir in local.properties.")
        val outDir = outputDirectory.get().asFile
        outDir.mkdirs()

        val cmd = mutableListOf("cargo", "ndk")
        abis.get().forEach { abi ->
            cmd.add("-t")
            cmd.add(abi)
        }
        cmd.addAll(listOf("--platform", "26", "-o", outDir.absolutePath, "build", "--locked"))
        if (releaseBuild.get()) cmd.add("--release")

        execOps.exec {
            workingDir = cargoToml.get().asFile.parentFile
            environment("ANDROID_NDK_HOME", ndk)
            val isWin = System.getProperty("os.name").lowercase().contains("win")
            if (isWin) {
                val llvmDlltool = File(ndk, "toolchains/llvm/prebuilt/windows-x86_64/bin/llvm-dlltool.exe")
                if (llvmDlltool.isFile) {
                    val shimDir = File(outDir.parentFile.parentFile, "rust-tools")
                    shimDir.mkdirs()
                    val dlltoolShim = File(shimDir, "dlltool.exe")
                    if (!dlltoolShim.exists() || dlltoolShim.length() != llvmDlltool.length()) {
                        llvmDlltool.copyTo(dlltoolShim, overwrite = true)
                    }
                    val currentPath = System.getenv("PATH").orEmpty()
                    environment("PATH", "${shimDir.absolutePath}${File.pathSeparator}$currentPath")
                }
            }
            commandLine(cmd)
        }
    }
}

fun resolveNdkHome(): String? {
    val localProps = Properties().apply {
        val f = rootProject.file("local.properties")
        if (f.exists()) f.inputStream().use { load(it) }
    }
    localProps.getProperty("ndk.dir")?.takeIf { File(it).isDirectory }?.let { return it }
    System.getenv("ANDROID_NDK_HOME")?.takeIf { File(it).isDirectory }?.let { return it }
    System.getenv("ANDROID_NDK_ROOT")?.takeIf { File(it).isDirectory }?.let { return it }
    val sdkDir = localProps.getProperty("sdk.dir")
        ?: System.getenv("ANDROID_HOME")
        ?: System.getenv("ANDROID_SDK_ROOT")
    if (sdkDir != null) {
        val ndkRoot = File(sdkDir, "ndk")
        val latest = ndkRoot.listFiles()?.filter { it.isDirectory }?.maxByOrNull { it.name }
        if (latest != null) return latest.absolutePath
    }
    return null
}

fun requestedAbis(): List<String> {
    val prop = project.findProperty("narzo.abis")?.toString()?.trim()
    if (!prop.isNullOrEmpty()) {
        return prop.split(',').map { it.trim() }.filter { it.isNotEmpty() }
    }
    return listOf("arm64-v8a", "armeabi-v7a", "x86_64")
}

android {
    namespace = "app.narzoshare"
    compileSdk = 37
    buildToolsVersion = "37.0.0"

    defaultConfig {
        applicationId = "app.narzoshare"
        minSdk = 26
        targetSdk = 36
        versionCode = 11
        versionName = "2.0.6"
        ndk.abiFilters.addAll(requestedAbis())
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

val rustDir = rootProject.file("rust")
val androidComponents = extensions.getByType(AndroidComponentsExtension::class.java)
androidComponents.onVariants { variant ->
    val capName = variant.name.replaceFirstChar { it.uppercase() }
    val isRelease = variant.buildType == "release"
    val taskProvider = tasks.register<CargoNdkTask>("cargoNdk$capName") {
        group = "rust"
        description = "Compile libnarzo_share.so via cargo-ndk for ${variant.name}"
        rustSrcDir.set(File(rustDir, "src"))
        rustAssetsDir.set(File(rustDir, "assets"))
        rustVendorDir.set(File(rustDir, "vendor"))
        cargoToml.set(File(rustDir, "Cargo.toml"))
        cargoLock.set(File(rustDir, "Cargo.lock"))
        abis.set(requestedAbis())
        releaseBuild.set(isRelease)
        ndkPath.set(resolveNdkHome())
        outputDirectory.set(layout.buildDirectory.dir("generated/rustJniLibs/${variant.name}"))
    }
    variant.sources.jniLibs?.addGeneratedSourceDirectory(
        taskProvider,
        CargoNdkTask::outputDirectory,
    )
}

dependencies {
}
