//! Builds whisper.cpp (a git submodule) and the shim in front of it.

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    let source = Path::new("whisper.cpp");
    assert!(source.join("CMakeLists.txt").exists(), "whisper.cpp is missing. Run: git submodule update --init");
    let target = env::var("TARGET").unwrap();
    let apple = target.contains("apple");
    let windows = target.contains("windows");
    let x86 = target.starts_with("x86_64");

    let mut whisper = cmake::Config::new(source);
    whisper.profile("Release");
    for (name, on) in [
        ("BUILD_SHARED_LIBS", false),
        ("WHISPER_BUILD_EXAMPLES", false),
        ("WHISPER_BUILD_TESTS", false),
        ("GGML_OPENMP", false),
        ("GGML_METAL", apple),
        ("GGML_METAL_EMBED_LIBRARY", apple),
        // Any x86 processor since 2013, whatever the one that builds. Without these, plain C: tens of times slower.
        ("GGML_NATIVE", false),
        ("GGML_AVX", x86),
        ("GGML_AVX2", x86),
        ("GGML_FMA", x86),
        ("GGML_F16C", x86),
        ("GGML_BMI2", x86),
    ] {
        whisper.define(name, if on { "ON" } else { "OFF" });
    }
    if windows {
        // The `cmake` crate writes release flags of its own for Visual Studio, without /O2: fifty times slower.
        for flags in ["CMAKE_C_FLAGS_RELEASE", "CMAKE_CXX_FLAGS_RELEASE"] {
            whisper.define(flags, "/MT /O2 /Ob2 /DNDEBUG");
        }
        whisper.cxxflag("/utf-8");
    }
    let built = whisper.build();

    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .static_crt(true)
        .file("src/shim.cpp")
        .include(source.join("include"))
        .include(source.join("ggml/include"))
        .compile("plume_shim");

    println!("cargo:rustc-link-search=native={}", built.join("lib").display());
    let mut libraries = vec!["parakeet", "whisper", "ggml", "ggml-cpu"];
    if apple {
        libraries.extend(["ggml-metal", "ggml-blas"]);
    }
    libraries.push("ggml-base");
    for library in libraries {
        println!("cargo:rustc-link-lib=static={library}");
    }
    if apple {
        for framework in ["Accelerate", "Foundation", "Metal", "MetalKit"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=c++");
        // Rust leaves out clang's own runtime, which whisper.cpp needs to know the version of macOS.
        let runtime = Command::new("clang").arg("--print-runtime-dir").output().expect("clang comes with the Xcode command line tools");
        println!("cargo:rustc-link-search=native={}", String::from_utf8_lossy(&runtime.stdout).trim());
        println!("cargo:rustc-link-lib=clang_rt.osx");
    } else if windows {
        println!("cargo:rustc-link-lib=advapi32");
    } else {
        println!("cargo:rustc-link-lib=stdc++");
    }
    for path in ["build.rs", "src/shim.cpp", "whisper.cpp/include", "whisper.cpp/src", "whisper.cpp/ggml"] {
        println!("cargo:rerun-if-changed={path}");
    }
}
