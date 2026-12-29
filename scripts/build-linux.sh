#!/usr/bin/env bash
set -Eeuo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "error: Linux packages must be built inside the ThreeStrands devcontainer" >&2
  exit 1
fi

if [[ "$(uname -m)" != "x86_64" ]]; then
  echo "error: the initial Linux release target is x86_64; current architecture is $(uname -m)" >&2
  exit 1
fi

release_build="${THREESTRANDS_RELEASE_BUILD:-0}"
if [[ "$release_build" != "0" && "$release_build" != "1" ]]; then
  echo "error: THREESTRANDS_RELEASE_BUILD must be 0 or 1" >&2
  exit 1
fi

skip_js_tests="${THREESTRANDS_SKIP_JS_TESTS:-0}"
if [[ "$skip_js_tests" != "0" && "$skip_js_tests" != "1" ]]; then
  echo "error: THREESTRANDS_SKIP_JS_TESTS must be 0 or 1" >&2
  exit 1
fi

ci_cargo_cache_rel="${THREESTRANDS_CI_CARGO_CACHE:-}"
if [[ -n "$ci_cargo_cache_rel" ]]; then
  if [[ "$ci_cargo_cache_rel" == /* || "$ci_cargo_cache_rel" == "." || "$ci_cargo_cache_rel" == ".." || "$ci_cargo_cache_rel" == ../* || "$ci_cargo_cache_rel" == */.. || "$ci_cargo_cache_rel" == */../* ]]; then
    echo "error: THREESTRANDS_CI_CARGO_CACHE must be a relative path inside the repository without .." >&2
    exit 1
  fi
  ci_cargo_cache="$project_root/$ci_cargo_cache_rel"
  if [[ -e "$ci_cargo_cache" && ! -w "$ci_cargo_cache" ]]; then
    sudo chown -R "$(id -u):$(id -g)" "$ci_cargo_cache"
  fi
  mkdir -p "$ci_cargo_cache/cargo-home" "$ci_cargo_cache/target"
  if [[ ! -w "$ci_cargo_cache/cargo-home" || ! -w "$ci_cargo_cache/target" ]]; then
    sudo chown -R "$(id -u):$(id -g)" "$ci_cargo_cache"
  fi
  export CARGO_HOME="$ci_cargo_cache/cargo-home"
  export CARGO_TARGET_DIR="$ci_cargo_cache/target"
fi

target_dir="${CARGO_TARGET_DIR:-$project_root/src-tauri/target}"

bundle_selection="${THREESTRANDS_LINUX_BUNDLES:-deb,rpm,appimage}"
case "$bundle_selection" in
  deb,rpm | deb,rpm,appimage) ;;
  *)
    echo "error: THREESTRANDS_LINUX_BUNDLES must be deb,rpm or deb,rpm,appimage" >&2
    exit 1
    ;;
esac

if [[ "$release_build" == "1" && "$bundle_selection" != "deb,rpm,appimage" ]]; then
  echo "error: release builds must produce deb,rpm,appimage" >&2
  exit 1
fi

if [[ "$release_build" == "1" ]]; then
  if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
    echo "error: TAURI_SIGNING_PRIVATE_KEY is required to sign the AppImage update" >&2
    exit 1
  fi
fi

report_build_resources() {
  echo "Linux build resources:"
  # Diagnostics are best-effort so they cannot hide the original build failure.
  df -h "$project_root" /tmp || true
  free -h || true
  if [[ -d "$target_dir" ]]; then
    du -sh "$target_dir" || true
  fi
}

build_failed() {
  local status=$?
  trap - ERR
  echo "Linux build failed (exit $status); reporting available resources" >&2
  report_build_resources
  exit "$status"
}
trap build_failed ERR

echo "Building ThreeStrands Linux x86-64 packages"
echo "Bundles: $bundle_selection"
echo "Node:  $(node --version)"
echo "pnpm:  $(pnpm --version)"
echo "Rust:  $(rustc --version)"
echo "Cargo: $(cargo --version)"
echo "Tauri: $(pnpm exec tauri --version)"

report_build_resources
pnpm install --frozen-lockfile
if [[ "$skip_js_tests" == "1" ]]; then
  echo "Skipping JavaScript tests (THREESTRANDS_SKIP_JS_TESTS=1)"
else
  pnpm test
fi
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --workspace

build_marker="$(mktemp)"
cleanup_paths=("$build_marker")
cleanup() {
  local path
  for path in "${cleanup_paths[@]}"; do
    rm -rf -- "$path"
  done
}
trap cleanup EXIT

# Release builds also sign the AppImage as an in-place update package.
build_args=(--bundles "$bundle_selection")
if [[ "$release_build" == "1" ]]; then
  build_args+=(--config src-tauri/tauri.updater.conf.json)
fi
pnpm tauri build "${build_args[@]}"

bundle_root="$target_dir/release/bundle"
artifact_dir="$project_root/artifacts/linux-amd64"
mkdir -p "$artifact_dir"
find "$artifact_dir" -mindepth 1 -maxdepth 1 -type f -delete

package_formats=(deb rpm)
if [[ "$bundle_selection" == "deb,rpm,appimage" ]]; then
  package_formats+=(appimage)
fi

# Tauri stages linuxdeploy tools below bundle/appimage/tools, where they
# also have .AppImage extensions. Collect only direct package outputs.
deb_package=""
rpm_package=""
appimage_package=""
for format in "${package_formats[@]}"; do
  extension="$format"
  mode=0644
  if [[ "$format" == appimage ]]; then
    extension=AppImage
    mode=0755
  fi
  mapfile -d '' packages < <(
    find "$bundle_root/$format" -maxdepth 1 -type f -newer "$build_marker" -name "*.$extension" -print0
  )
  if [[ "${#packages[@]}" != "1" ]]; then
    echo "error: expected exactly one .$extension package; found ${#packages[@]}" >&2
    exit 1
  fi
  package="${packages[0]}"
  artifact="$artifact_dir/${package##*/}"
  install -m "$mode" "$package" "$artifact"
  printf -v "${format}_package" '%s' "$artifact"
  if [[ "$format" == appimage && "$release_build" == "1" ]]; then
    if [[ ! -f "$package.sig" || ! "$package.sig" -nt "$build_marker" ]]; then
      echo "error: missing current AppImage signature for ${package##*/}" >&2
      exit 1
    fi
    install -m 0644 "$package.sig" "$artifact.sig"
  fi
done

native_binary="$target_dir/release/threestrands"

if [[ "$(dpkg-deb -f "$deb_package" Architecture)" != "amd64" ]]; then
  echo "error: Debian package is not amd64" >&2
  exit 1
fi

if [[ "$(rpm -qp --queryformat '%{ARCH}' "$rpm_package")" != "x86_64" ]]; then
  echo "error: RPM package is not x86_64" >&2
  exit 1
fi

if ! file "$native_binary" | grep -Eq 'x86-64|x86_64'; then
  echo "error: native executable is not x86-64" >&2
  exit 1
fi

dpkg-deb -I "$deb_package" > "$artifact_dir/debian-package-info.txt"
rpm -qpR "$rpm_package" > "$artifact_dir/rpm-requires.txt"
ldd "$native_binary" > "$artifact_dir/native-library-dependencies.txt"

if [[ "$bundle_selection" == "deb,rpm,appimage" ]]; then
  if ! file "$appimage_package" | grep -Eq 'x86-64|x86_64'; then
    echo "error: AppImage is not x86-64" >&2
    exit 1
  fi

  appimage_extract_dir="$(mktemp -d)"
  cleanup_paths+=("$appimage_extract_dir")
  (
    cd "$appimage_extract_dir"
    "$appimage_package" --appimage-extract >/dev/null
  )
  test -f "$appimage_extract_dir/squashfs-root/AppRun"
fi

(
  cd "$artifact_dir"
  checksum_files=(./*.deb ./*.rpm)
  if [[ "$bundle_selection" == "deb,rpm,appimage" ]]; then
    checksum_files+=(./*.AppImage)
  fi
  sha256sum "${checksum_files[@]}" > SHA256SUMS
)

echo "Linux artifacts:"
find "$artifact_dir" -maxdepth 1 -type f -print | sort

if [[ -n "$ci_cargo_cache_rel" && "${THREESTRANDS_CI_CARGO_CACHE_HIT:-}" != "true" ]]; then
  node scripts/prune-cargo-cache.mjs "$CARGO_TARGET_DIR"
fi
