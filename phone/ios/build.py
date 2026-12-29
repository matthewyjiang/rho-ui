"""Build the device library and resources for Xcode; on Linux also link the host."""

import os
import shutil
import subprocess
import sys
from pathlib import Path

IOS = Path(__file__).resolve().parent
TARGET = 'aarch64-apple-ios'
OUT = IOS.parent / 'target'
LINUX = sys.platform == 'linux'

os.chdir(IOS)
os.environ['IPHONEOS_DEPLOYMENT_TARGET'] = '26.0'
if LINUX:
    sdk = Path.home() / '.swiftpm/swift-sdks/darwin.artifactbundle'
    root = sdk / 'Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS27.0.sdk'
    if not root.is_dir():
        sys.exit(f'Missing iPhoneOS SDK: {root}')
    swift = Path.home() / '.local/share/mise/installs/swift/6.4.0/usr/bin'
    os.environ.update(SDKROOT=str(root), PATH=f'{swift}:{os.environ["PATH"]}',
                      CC_aarch64_apple_ios=str(swift / 'clang'), CXX_aarch64_apple_ios=str(swift / 'clang++'),
                      AR_aarch64_apple_ios=str(swift / 'llvm-ar'), RANLIB_aarch64_apple_ios=str(swift / 'llvm-ranlib'))

OUT.mkdir(exist_ok=True)
target = Path(os.environ.get('CARGO_TARGET_DIR', OUT)).resolve()
args = ['--locked', '--target', TARGET]
if LINUX:
    subprocess.run(['cargo', 'check', *args], check=True)

libs = OUT / 'native-libs.txt'
subprocess.run(['cargo', 'rustc', *args, '--release', '--', '--print', f'native-static-libs={libs}'], check=True)
archive = target / TARGET / 'release/librho_nsh.a'
response = OUT / 'rho-link.rsp'
scanner = OUT / 'PairScanner.o'
iphone = root if LINUX else subprocess.check_output(['xcrun', '--sdk', 'iphoneos', '--show-sdk-path'], text=True).strip()
resources = ['-resource-dir', sdk / 'Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift'] if LINUX else []
subprocess.run(['swiftc', *resources, '-sdk', iphone, '-target', 'arm64-apple-ios26.0', '-swift-version', '6',
                '-parse-as-library', '-O', '-emit-object', 'Rho/PairScanner.swift', '-o', scanner], check=True)
response.write_text(f'"{archive}"\n"{scanner}"\n-L"{iphone}/usr/lib/swift"\n' + libs.read_text())

assets = OUT / 'nsh/assets/@nsh-app-nsh'
if assets.exists():
    shutil.rmtree(assets)
shutil.copytree(IOS.parent / 'assets', assets)

if LINUX:
    builtins = sdk / 'Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/clang/21/lib/darwin/libclang_rt.ios.a'
    subprocess.run(['clang', '-target', 'arm64-apple-ios26.0', '-isysroot', root,
                    f'-fuse-ld={sdk}/toolset/bin/ld64.lld', '-nostdlib', '-ObjC', '-Wl,-dead_strip,-platform_version,ios,26.0,27.0',
                    'Rho/main.c', f'@{response}', builtins, '-o', target / TARGET / 'release/rho'], check=True)
