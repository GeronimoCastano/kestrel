#!/usr/bin/env bash
# Prints the Homebrew formula for a release from its SHA256SUMS, for the tap at
# github.com/GeronimoCastano/homebrew-kestrel:
#
#   tools/homebrew-formula.sh 0.4.1 SHA256SUMS > Formula/kestrel.rb
#
# A third argument replaces the download location, so CI can install a build that is
# not released yet. A fourth argument names a local Kestrel UI archive to build in place
# of the release below.
#
# The formula builds Kestrel UI itself. Homebrew trusts the one formula a user names, so
# a dependency on a second formula in this tap would refuse to load for new users.
set -euo pipefail

version=${1#v}
sums=$2
base=${3:-https://github.com/GeronimoCastano/kestrel/releases/download/v$version}
ui_version=1.3.0
ui_url=https://github.com/GeronimoCastano/kestrel-ui/releases/download/v$ui_version/kestrel-ui-$ui_version.tar.gz
ui_sha=dcc214edb851e4f1ecac4fa7b02893e7764a53215530f0622350ca26e04ba658
if [ -n "${4:-}" ]; then
    ui_url=file://$4
    ui_sha=$(shasum -a 256 "$4" | cut -d' ' -f1)
fi

sum() {
    local line
    line=$(grep -E "[[:space:]]\*?$1\$" "$sums") || { echo "$sums has no $1" >&2; exit 1; }
    echo "${line%% *}"
}

cat <<EOF
class Kestrel < Formula
  desc "Programming language with checked contracts, proofs, and a native backend"
  homepage "https://github.com/GeronimoCastano/kestrel"
  version "$version"
  license "MIT"
$(if [ "$version" = 0.9.0 ]; then echo '  revision 1'; fi)

  livecheck do
    url :stable
    strategy :github_latest
  end

  on_macos do
    on_arm do
      url "$base/kestrel-aarch64-apple-darwin.tar.gz"
      sha256 "$(sum kestrel-aarch64-apple-darwin.tar.gz)"
    end
    on_intel do
      url "$base/kestrel-x86_64-apple-darwin.tar.gz"
      sha256 "$(sum kestrel-x86_64-apple-darwin.tar.gz)"
    end
  end

  on_linux do
    url "$base/kestrel-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "$(sum kestrel-x86_64-unknown-linux-gnu.tar.gz)"

    # macOS supplies Clang with the Command Line Tools and LAPACK with Accelerate.
    depends_on "llvm"
    depends_on "openblas"
  end

  # Kestrel UI builds with CMake and links these libraries. Z3 decides the \`smt\` steps
  # in proofs.
  depends_on "cmake" => :build
  depends_on "ninja" => :build
  depends_on "pkgconf" => :build
  depends_on "freetype"
  depends_on "fribidi"
  depends_on "harfbuzz"
  depends_on "libunibreak"
  depends_on "sdl3"
  depends_on "sqlite"
  depends_on "z3"

  uses_from_macos "curl"

  # The native engine, its headers and the kui modules.
  resource "kestrel-ui" do
    url "$ui_url"
    sha256 "$ui_sha"
  end

  def install
    # The wrapper names the KUI source tree and the Homebrew library directory so
    # import kui.app and kestrel build work without any shell configuration.
    libexec.install "kestrel"
    resource("kestrel-ui").stage do
      system "cmake", "-S", ".", "-B", "build", "-G", "Ninja",
        "-DCMAKE_BUILD_TYPE=Release", *std_cmake_args(install_prefix: libexec/"ui")
      system "cmake", "--build", "build", "--target", "kui"
      system "cmake", "--install", "build"
    end
    env = {
      KESTREL_LIBRARY_PATH: opt_libexec/"ui/share/kestrel-ui",
      LIBRARY_PATH:         [opt_libexec/"ui/lib", HOMEBREW_PREFIX/"lib"].join(":"),
    }
    if OS.linux?
      env[:KESTREL_CC] = Formula["llvm"].opt_bin/"clang"
      env[:KESTREL_LAPACK] = Formula["openblas"].opt_lib/shared_library("libopenblas")
    end
    (bin/"kestrel").write_env_script libexec/"kestrel", **env

    generate_completions_from_executable(bin/"kestrel", "completions", shells: [:bash, :zsh, :fish])
  end

  test do
    assert_match "kestrel #{version}", shell_output("#{bin}/kestrel --version")
    (testpath/"hello.kes").write 'print("Hello, Kestrel!")'
    assert_equal "Hello, Kestrel!", shell_output("#{bin}/kestrel run #{testpath}/hello.kes").strip
    (testpath/"batteries.kes").write <<~KES
      import std.numeric.linalg
      let A := Tensor([2.0, 1.0, 1.0, 3.0], shape = (2, 2))
      print((A @ linalg.inverse(A) - Tensor([1.0, 0.0, 0.0, 1.0], shape = (2, 2))).norm() < 1e-12)
      theorem positive(n : Int) : n > 0 requires h : n >= 1 {smt}
    KES
    assert_equal "true", shell_output("#{bin}/kestrel run #{testpath}/batteries.kes").strip
    (testpath/"window.kes").write <<~KES
      import kui.app.{run, Ui}
      import kui.ui.{Node, text}
      class State { new() {} }
      function view(s : State, mut ui : Ui[State]) : Node or Error = text("Hello")
      run("Hello", 320, 180, State(), view)?
    KES
    ENV["KUI_HEADLESS"] = "1"
    ENV["KUI_HEADLESS_OFFSCREEN"] = "1"
    ENV["KUI_FRAMES"] = "2"
    ENV["KUI_SNAPSHOT"] = (testpath/"window.png").to_s
    system bin/"kestrel", "run", testpath/"window.kes"
    assert_path_exists testpath/"window.png"
  end
end
EOF
