#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
cd -- "$SCRIPT_DIR"

die() {
    printf '错误：%s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
用法：
  ./build.sh                  默认构建全部产物（桌面端 .deb + 公网中转服务端 .tar.gz）
  ./build.sh all              同默认，构建桌面端 .deb 与公网中转服务端 .tar.gz
  ./build.sh desktop          仅构建桌面端 Debian 安装包（别名：native）
  ./build.sh relay            仅构建公网中转服务端安装包（liteterm-relay .tar.gz）
  ./build.sh relay --skip-build
                              复用已编译的 target/release/liteterm-relay 直接打包（供 CI 使用）
  ./build.sh ci               执行等价 GitHub Actions CI 的本地全链路校验（fmt/clippy/metadata/全量打包）
  ./build.sh -h | --help      显示此帮助信息
EOF
}

TARGET="all"
SKIP_BUILD=0

while (( $# > 0 )); do
    case "$1" in
        all|desktop|native|relay|ci)
            if [[ "$TARGET" != "all" && "$TARGET" != "$1" ]]; then
                die "只能指定一个构建目标（已指定 $TARGET，收到 $1）"
            fi
            TARGET="$1"
            shift
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            usage >&2
            die "未知参数：$1"
            ;;
    esac
done

if [[ "$TARGET" == "native" ]]; then
    TARGET="desktop"
fi

REQUIRED_PACKAGER_VERSION="0.11.8"
CARGO_TOML="$SCRIPT_DIR/Cargo.toml"
DIST_DIR="$SCRIPT_DIR/dist/installers"
RELAY_TEMPLATES_DIR="$SCRIPT_DIR/packaging/relay"

if [[ ! -f "$CARGO_TOML" ]]; then
    die "未找到 Cargo.toml：$CARGO_TOML"
fi

PACKAGE_VERSION="$(awk '
    /^\[package\]$/ { in_package = 1; next }
    /^\[/ { if (in_package) exit }
    in_package && /^[[:space:]]*version[[:space:]]*=/ {
        value = $0
        sub(/^[^"]*"/, "", value)
        sub(/".*$/, "", value)
        print value
        exit
    }
' "$CARGO_TOML")"
[[ -n "$PACKAGE_VERSION" ]] || die "无法从 Cargo.toml 读取 [package] version"

detect_arch() {
    if command -v dpkg >/dev/null 2>&1; then
        dpkg --print-architecture
        return 0
    fi
    case "$(uname -m)" in
        x86_64|amd64) echo "amd64" ;;
        aarch64|arm64) echo "arm64" ;;
        *) uname -m ;;
    esac
}

validate_dist_dir() {
    # 仅操作本脚本拥有的 dist/installers，拒绝符号链接或异常路径。
    local expected_dist_dir="$SCRIPT_DIR/dist/installers"
    [[ "$DIST_DIR" == "$expected_dist_dir" ]] || die "安装包输出路径保护校验失败：$DIST_DIR"
    [[ ! -L "$SCRIPT_DIR/dist" ]] || die "拒绝操作符号链接目录：$SCRIPT_DIR/dist"
    [[ ! -L "$DIST_DIR" ]] || die "拒绝操作符号链接目录：$DIST_DIR"
    if [[ -e "$DIST_DIR" && ! -d "$DIST_DIR" ]]; then
        die "安装包输出路径不是目录：$DIST_DIR"
    fi
}

DEB_ARCH="$(detect_arch)"
[[ -n "$DEB_ARCH" ]] || die "无法识别目标架构"

if (( SKIP_BUILD == 0 )); then
    command -v cargo >/dev/null 2>&1 || die "未找到 cargo"
fi

DESKTOP_PACKAGE=""
RELAY_PACKAGE=""

build_desktop() {
    command -v dpkg >/dev/null 2>&1 || die "未找到 dpkg"
    command -v dpkg-deb >/dev/null 2>&1 || die "未找到 dpkg-deb"

    local packager_version_output packager_version
    packager_version_output="$(cargo packager --version 2>&1 || true)"
    packager_version="$(awk 'NF { version = $NF } END { print version }' <<< "$packager_version_output")"
    if [[ "$packager_version" != "$REQUIRED_PACKAGER_VERSION" ]]; then
        echo "安装 cargo-packager $REQUIRED_PACKAGER_VERSION..."
        cargo install cargo-packager --version "$REQUIRED_PACKAGER_VERSION" --locked --force
        packager_version_output="$(cargo packager --version 2>&1 || true)"
        packager_version="$(awk 'NF { version = $NF } END { print version }' <<< "$packager_version_output")"
    fi
    if [[ "$packager_version" != "$REQUIRED_PACKAGER_VERSION" ]]; then
        die "cargo-packager 版本不符合要求（需要 $REQUIRED_PACKAGER_VERSION，实际版本：${packager_version:-缺失}；完整输出：${packager_version_output:-缺失}）"
    fi

    if (( SKIP_BUILD == 0 )); then
        echo "=== LiteTerm 桌面端 release 编译 ==="
        cargo build --release --locked --bin liteterm-native
    fi

    local binary="$SCRIPT_DIR/target/release/liteterm-native"
    [[ -x "$binary" ]] || die "未找到 LiteTerm release 构建产物：$binary"

    validate_dist_dir
    if [[ -d "$DIST_DIR" ]]; then
        rm -rf -- "$DIST_DIR"
    fi
    mkdir -p -- "$DIST_DIR"

    echo "=== Debian 安装包生成 ==="
    cargo packager --release --formats deb --verbose

    mapfile -t deb_candidates < <(find "$DIST_DIR" -maxdepth 1 -type f -name '*.deb' -print)
    [[ "${#deb_candidates[@]}" -eq 1 ]] || \
        die "cargo-packager 应生成且仅生成一个 .deb，实际 ${#deb_candidates[@]} 个"

    local package="$DIST_DIR/LiteTerm_${PACKAGE_VERSION}_${DEB_ARCH}.deb"
    if [[ "${deb_candidates[0]}" != "$package" ]]; then
        mv -- "${deb_candidates[0]}" "$package"
    fi

    mapfile -t outputs < <(find "$DIST_DIR" -maxdepth 1 -type f -print)
    [[ "${#outputs[@]}" -eq 1 && "${outputs[0]}" == "$package" ]] || \
        die "安装包输出目录中存在非预期文件"

    local control_package control_version control_arch control_depends
    control_package="$(dpkg-deb -f "$package" Package)" || die "无法读取 Debian Package 字段"
    control_version="$(dpkg-deb -f "$package" Version)" || die "无法读取 Debian Version 字段"
    control_arch="$(dpkg-deb -f "$package" Architecture)" || die "无法读取 Debian Architecture 字段"
    control_depends="$(dpkg-deb -f "$package" Depends)" || die "无法读取 Debian Depends 字段"

    [[ "$control_package" == "liteterm-native" ]] || die "Package 字段错误：$control_package"
    [[ "$control_version" == "$PACKAGE_VERSION" ]] || die "Version 字段错误：$control_version"
    [[ "$control_arch" == "$DEB_ARCH" ]] || die "Architecture 字段错误：$control_arch"

    local dependency
    for dependency in libc6 libgcc-s1 libudev1 zlib1g; do
        if ! awk -F',' -v expected="$dependency" '
            {
                for (i = 1; i <= NF; i++) {
                    item = $i
                    sub(/^[[:space:]]+/, "", item)
                    sub(/[[:space:]]+$/, "", item)
                    sub(/[[:space:]]*\(.*/, "", item)
                    if (item == expected) found = 1
                }
            }
            END { exit(found ? 0 : 1) }
        ' <<< "$control_depends"; then
            die "Depends 缺少 $dependency：$control_depends"
        fi
    done

    local verify_dir
    verify_dir="$(mktemp -d "${TMPDIR:-/tmp}/liteterm-native-deb.XXXXXX")"
    dpkg-deb -x "$package" "$verify_dir"

    local package_binary="$verify_dir/usr/bin/liteterm-native"
    [[ -x "$package_binary" ]] || { rm -rf -- "$verify_dir"; die "包内缺少可执行文件 /usr/bin/liteterm-native"; }

    local desktop_file="$verify_dir/usr/share/applications/liteterm-native.desktop"
    [[ -f "$desktop_file" ]] || { rm -rf -- "$verify_dir"; die "包内缺少 liteterm-native.desktop"; }
    grep -Fxq 'Exec=liteterm-native' "$desktop_file" || { rm -rf -- "$verify_dir"; die "desktop 入口缺少 Exec=liteterm-native"; }
    grep -Fxq 'Icon=liteterm-native' "$desktop_file" || { rm -rf -- "$verify_dir"; die "desktop 入口缺少 Icon=liteterm-native"; }

    local size icon
    for size in 32x32 128x128 256x256 512x512 1024x1024; do
        icon="$verify_dir/usr/share/icons/hicolor/$size/apps/liteterm-native.png"
        [[ -f "$icon" ]] || { rm -rf -- "$verify_dir"; die "包内缺少 $size 图标"; }
    done
    rm -rf -- "$verify_dir"

    DESKTOP_PACKAGE="$package"
}

build_relay() {
    command -v tar >/dev/null 2>&1 || die "未找到 tar"
    [[ -f "$RELAY_TEMPLATES_DIR/Dockerfile" ]] || die "缺少模板：$RELAY_TEMPLATES_DIR/Dockerfile"
    [[ -f "$RELAY_TEMPLATES_DIR/deploy.sh" ]] || die "缺少脚本：$RELAY_TEMPLATES_DIR/deploy.sh"
    [[ -f "$RELAY_TEMPLATES_DIR/liteterm-relay.service" ]] || die "缺少模板：$RELAY_TEMPLATES_DIR/liteterm-relay.service"
    [[ -f "$RELAY_TEMPLATES_DIR/nginx-relay.conf.example" ]] || die "缺少模板：$RELAY_TEMPLATES_DIR/nginx-relay.conf.example"
    [[ -f "$RELAY_TEMPLATES_DIR/Caddyfile.example" ]] || die "缺少模板：$RELAY_TEMPLATES_DIR/Caddyfile.example"
    [[ -f "$RELAY_TEMPLATES_DIR/README.md" ]] || die "缺少模板：$RELAY_TEMPLATES_DIR/README.md"

    local musl_target
    case "$DEB_ARCH" in
        amd64) musl_target="x86_64-unknown-linux-musl" ;;
        arm64) musl_target="aarch64-unknown-linux-musl" ;;
        *) die "暂不支持架构 $DEB_ARCH 的 musl 静态编译" ;;
    esac

    if (( SKIP_BUILD == 0 )); then
        if command -v rustup >/dev/null 2>&1; then
            if ! rustup target list --installed | grep -Fxq "$musl_target"; then
                echo "安装 Rust musl 目标：$musl_target..."
                rustup target add "$musl_target"
            fi
        fi
        echo "=== LiteTerm Relay 服务端 musl 全静态编译 ($musl_target) ==="
        cargo build --release --locked -p liteterm-relay --target "$musl_target"
    fi

    local binary="$SCRIPT_DIR/target/$musl_target/release/liteterm-relay"
    [[ -x "$binary" ]] || die "未找到 liteterm-relay musl 构建产物：$binary"

    # 校验静态链接，确保在 CentOS 7 (glibc 2.17) 等老系统及 scratch 容器内零依赖运行
    if command -v ldd >/dev/null 2>&1; then
        local ldd_output
        ldd_output="$(ldd "$binary" 2>&1 || true)"
        if ! grep -Eq 'statically linked|not a dynamic executable' <<< "$ldd_output"; then
            die "liteterm-relay 未静态链接：$ldd_output"
        fi
    fi

    # 仅在可执行文件架构与宿主机一致时快速自检 --help
    "$binary" --help >/dev/null || die "liteterm-relay --help 自检失败"

    validate_dist_dir
    mkdir -p -- "$DIST_DIR"
    find "$DIST_DIR" -maxdepth 1 -type f -name 'LiteTerm-Relay_*.tar.gz' -delete

    local bundle_name="LiteTerm-Relay_${PACKAGE_VERSION}_linux_${DEB_ARCH}"
    local package="$DIST_DIR/${bundle_name}.tar.gz"

    echo "=== LiteTerm Relay 服务端发布包生成 ==="
    local stage_dir
    stage_dir="$(mktemp -d "${TMPDIR:-/tmp}/liteterm-relay-pkg.XXXXXX")"
    mkdir -p -- "$stage_dir/$bundle_name"
    install -m 0755 "$binary" "$stage_dir/$bundle_name/liteterm-relay"
    install -m 0755 "$RELAY_TEMPLATES_DIR/deploy.sh" "$stage_dir/$bundle_name/deploy.sh"
    install -m 0644 "$RELAY_TEMPLATES_DIR/Dockerfile" "$stage_dir/$bundle_name/Dockerfile"
    install -m 0644 "$RELAY_TEMPLATES_DIR/liteterm-relay.service" "$stage_dir/$bundle_name/liteterm-relay.service"
    install -m 0644 "$RELAY_TEMPLATES_DIR/nginx-relay.conf.example" "$stage_dir/$bundle_name/nginx-relay.conf.example"
    install -m 0644 "$RELAY_TEMPLATES_DIR/Caddyfile.example" "$stage_dir/$bundle_name/Caddyfile.example"
    install -m 0644 "$RELAY_TEMPLATES_DIR/README.md" "$stage_dir/$bundle_name/README.md"

    tar -C "$stage_dir" -czf "$package" "$bundle_name"
    rm -rf -- "$stage_dir"

    [[ -s "$package" ]] || die "生成的 Relay 压缩包为空：$package"
    local tar_listing entry
    tar_listing="$(tar -tzf "$package")"
    for entry in liteterm-relay deploy.sh Dockerfile liteterm-relay.service nginx-relay.conf.example Caddyfile.example README.md; do
        grep -Fxq "${bundle_name}/${entry}" <<< "$tar_listing" || \
            die "Relay 压缩包缺少文件：${bundle_name}/${entry}"
    done

    RELAY_PACKAGE="$package"
}

run_ci_checks() {
    echo "=== 等价 GitHub CI 校验：Cargo metadata (--locked) ==="
    cargo metadata --manifest-path "$CARGO_TOML" --locked --no-deps >/dev/null

    echo "=== 等价 GitHub CI 校验：rustfmt ==="
    cargo fmt --all -- --check

    echo "=== 等价 GitHub CI 校验：Clippy（仅产物二进制，不编译测试目标）==="
    cargo clippy --locked --bin liteterm-native
    cargo clippy --locked -p liteterm-relay

    if command -v python3 >/dev/null 2>&1; then
        echo "=== 等价 GitHub CI 校验：workflow YAML 与版本脚本校验 ==="
        python3 - <<'PY'
from pathlib import Path
import importlib.util

try:
    import yaml
except ImportError:
    yaml = None

if yaml is not None:
    for wf in sorted(Path(".github/workflows").glob("*.yml")):
        yaml.safe_load(wf.read_text(encoding="utf-8"))

spec = importlib.util.spec_from_file_location("bump_version", "scripts/bump_version.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
manifest = Path("Cargo.toml").read_text(encoding="utf-8")
lock = Path("Cargo.lock").read_text(encoding="utf-8")
ver = mod.read_current_version(manifest)
assert mod.LOCK_PACKAGE_RE.search(lock), "Cargo.lock 缺少 liteterm-native 版本条目"
print(f"CI 校验通过：Cargo.toml={'.'.join(map(str, ver))}，workflow 与 bump_version.py 正常")
PY
    fi
}

case "$TARGET" in
    all)
        build_desktop
        build_relay
        ;;
    desktop)
        build_desktop
        ;;
    relay)
        build_relay
        ;;
    ci)
        run_ci_checks
        build_desktop
        build_relay
        ;;
esac

if [[ -n "$DESKTOP_PACKAGE" ]]; then
    ABS_DESKTOP="$(realpath -- "$DESKTOP_PACKAGE")"
    REL_DESKTOP="${DESKTOP_PACKAGE#"$SCRIPT_DIR/"}"
    printf 'Debian 安装包：%s\n' "$ABS_DESKTOP"
    printf '可复制安装命令（在 %s 执行）：sudo apt install ./%s\n' "$SCRIPT_DIR" "$REL_DESKTOP"
fi

if [[ -n "$RELAY_PACKAGE" ]]; then
    ABS_RELAY="$(realpath -- "$RELAY_PACKAGE")"
    REL_RELAY="${RELAY_PACKAGE#"$SCRIPT_DIR/"}"
    printf '公网中转服务端包：%s\n' "$ABS_RELAY"
    RELAY_BASE="$(basename -- "$REL_RELAY")"
    printf '云服务器一键部署：tar -xzf %s && cd %s && sudo ./deploy.sh\n' "$RELAY_BASE" "${RELAY_BASE%.tar.gz}"
fi
