# Reads the built native exe's Windows resources and C runtime imports and
# checks them against what tauri-build gives today's Scribe.exe
# (native/build.rs, windows_exe): the version information from
# app/src-tauri/tauri.conf.json (the product name of the exe's flavor, the
# publisher, the version), the app icon under Tauri's resource id, the
# application manifest, and no Visual C++ runtime DLL among its imports.
#
# Reads the file only; it never starts the exe. Keep this file ASCII
# (Windows PowerShell 5 reads a script without a byte order mark in the
# system code page).
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    # The version the exe was built with: SCRIBE_NATIVE_VERSION, else the
    # engine crate's.
    [string]$Version = '',
    # dev or stable, as SCRIBE_NATIVE_FLAVOR.
    [string]$Flavor = 'dev'
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$exePath = (Resolve-Path $Exe).Path
$failures = New-Object System.Collections.Generic.List[string]

function Check([string]$Name, [bool]$Ok, [string]$Evidence) {
    if ($Ok) { Write-Host "PASS  $Name ($Evidence)" }
    else {
        Write-Host "FAIL  $Name ($Evidence)"
        $failures.Add($Name)
    }
}

# What today's exe carries, from the Tauri configuration it is built from.
$conf = Get-Content (Join-Path $repo 'app\src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json
$devConf = Get-Content (Join-Path $repo 'app\src-tauri\tauri.dev-flavor.conf.json') -Raw | ConvertFrom-Json
$product = if ($Flavor -eq 'stable') { $conf.productName } else { $devConf.productName }
$publisher = $conf.bundle.publisher
if (-not $Version) {
    $line = Select-String -Path (Join-Path $repo 'crates\scribe-core\Cargo.toml') -Pattern '^version = "([^"]+)"$' |
        Select-Object -First 1
    $Version = $line.Matches[0].Groups[1].Value
}
$core = ($Version -split '\+')[0] -split '-' | Select-Object -First 1
$numbers = @($core -split '\.' | ForEach-Object { [int]$_ })
while ($numbers.Count -lt 3) { $numbers += 0 }
$build = 0
if ($Version.Contains('+')) { [void][int]::TryParse(($Version -split '\+')[1], [ref]$build) }
$numeric = '{0}.{1}.{2}.{3}' -f $numbers[0], $numbers[1], $numbers[2], $build

# 1. The version information, as Windows reads it.
$info = (Get-Item $exePath).VersionInfo
Check 'ProductName is the product name' ($info.ProductName -ceq $product) "'$($info.ProductName)', expected '$product'"
Check 'FileDescription is the product name' ($info.FileDescription -ceq $product) "'$($info.FileDescription)', expected '$product'"
Check 'CompanyName is the publisher' ($info.CompanyName -ceq $publisher) "'$($info.CompanyName)', expected '$publisher'"
Check 'ProductVersion is the version' ($info.ProductVersion -ceq $Version) "'$($info.ProductVersion)', expected '$Version'"
Check 'FileVersion is the version' ($info.FileVersion -ceq $Version) "'$($info.FileVersion)', expected '$Version'"
$fileNumeric = '{0}.{1}.{2}.{3}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart
$productNumeric = '{0}.{1}.{2}.{3}' -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart
Check 'the numeric file and product versions' ($fileNumeric -eq $numeric -and $productNumeric -eq $numeric) "file $fileNumeric, product $productNumeric, expected $numeric"
Check 'InternalName tells the native exe apart' ($info.InternalName -ceq 'scribe-native') "'$($info.InternalName)'"

# 2. The icon and the manifest, read from the file as data.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ExeResources {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);
    [DllImport("kernel32.dll")]
    static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr FindResourceW(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr LoadResource(IntPtr module, IntPtr info);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr LockResource(IntPtr data);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint SizeofResource(IntPtr module, IntPtr info);
    // LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE: nothing runs.
    const uint AS_DATA = 0x2 | 0x20;
    public static byte[] Read(string path, int type, int name) {
        IntPtr module = LoadLibraryExW(path, IntPtr.Zero, AS_DATA);
        if (module == IntPtr.Zero) throw new System.ComponentModel.Win32Exception();
        try {
            IntPtr info = FindResourceW(module, (IntPtr)name, (IntPtr)type);
            if (info == IntPtr.Zero) return null;
            IntPtr data = LockResource(LoadResource(module, info));
            byte[] bytes = new byte[SizeofResource(module, info)];
            Marshal.Copy(data, bytes, 0, bytes.Length);
            return bytes;
        } finally { FreeLibrary(module); }
    }
}
'@
$RT_GROUP_ICON = 14
$RT_MANIFEST = 24
$icon = [ExeResources]::Read($exePath, $RT_GROUP_ICON, 32512)
# A group icon directory: reserved 0, type 1, then the image count.
$images = if ($icon) { [BitConverter]::ToUInt16($icon, 4) } else { 0 }
$ico = [System.IO.File]::ReadAllBytes((Join-Path $repo 'app\src-tauri\icons\icon.ico'))
$expectedImages = [BitConverter]::ToUInt16($ico, 4)
Check 'the app icon is resource 32512 with every image of icon.ico' ($icon -and $images -eq $expectedImages) "$images image(s), icon.ico has $expectedImages"

$manifestBytes = [ExeResources]::Read($exePath, $RT_MANIFEST, 1)
$manifest = if ($manifestBytes) { [System.Text.Encoding]::UTF8.GetString($manifestBytes) } else { '' }
Check 'an application manifest is embedded (resource 1)' ([bool]$manifestBytes) "$($manifest.Length) characters"
Check 'the manifest keeps Common Controls v6' ($manifest -match 'name="Microsoft\.Windows\.Common-Controls"\s+version="6\.0\.0\.0"') 'Microsoft.Windows.Common-Controls 6.0.0.0'
Check 'the manifest declares per-monitor DPI awareness v2' ($manifest -match '<dpiAwareness[^>]*>\s*PerMonitorV2') ([regex]::Match($manifest, '<dpiAwareness[^>]*>[^<]*').Value)
Check 'the manifest asks for the segment heap' ($manifest -match '<heapType[^>]*>\s*SegmentHeap\s*</heapType>') ([regex]::Match($manifest, '<heapType[^>]*>[^<]*').Value)
Check 'the manifest runs as the invoker' ($manifest -match 'requestedExecutionLevel level="asInvoker" uiAccess="false"') ([regex]::Match($manifest, '<requestedExecutionLevel[^>]*>').Value)
$manifests = ([regex]::Matches($manifest, '<assembly ')).Count
Check 'one manifest, not two merged' ($manifests -eq 1) "$manifests assembly element(s)"

# 3. The C runtime: the Visual C++ runtime linked in, the Universal CRT
#    from Windows, as today's exe.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) { throw 'dumpbin.exe was not found' }
$imports = @(& $dumpbin /nologo /dependents $exePath | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '\.dll$' })
if ($LASTEXITCODE -ne 0) { throw "dumpbin failed with $LASTEXITCODE" }
$vcruntime = @($imports | Where-Object { $_ -match '^(vcruntime|msvcp)\d+' })
Check 'no Visual C++ runtime DLL is imported' ($vcruntime.Count -eq 0) "imports: $($imports -join ', ')"

if ($failures.Count -gt 0) {
    throw "$($failures.Count) check(s) failed: $($failures -join '; ')"
}
Write-Host "The exe carries today's version information, icon and C runtime, and its manifest."
