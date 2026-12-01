# Makes a Start menu shortcut that carries an AppUserModelID, the way the
# installer's shortcut does, so Windows knows who a toast from that ID is
# (docs/NATIVE-PHASE2.md, step 5). Used by run.py's "installed copy" scenario.
# It writes into the user's Start menu, so it runs on a throwaway CI runner only.
param(
  [Parameter(Mandatory)] [string] $Path,
  [Parameter(Mandatory)] [string] $Target,
  [Parameter(Mandatory)] [string] $AppId
)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script writes a Start menu shortcut" }

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ShortcutWriter {
  [ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink { }
  [ComImport, Guid("0000010b-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IPersistFile {
    void GetClassID(out Guid classId);
    [PreserveSig] int IsDirty();
    void Load([MarshalAs(UnmanagedType.LPWStr)] string fileName, int mode);
    void Save([MarshalAs(UnmanagedType.LPWStr)] string fileName, [MarshalAs(UnmanagedType.Bool)] bool remember);
    void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string fileName);
    void GetCurFile([MarshalAs(UnmanagedType.LPWStr)] out string fileName);
  }
  [StructLayout(LayoutKind.Sequential, Pack = 4)]
  struct PropertyKey { public Guid FormatId; public uint PropertyId; }
  [StructLayout(LayoutKind.Sequential)]
  struct PropVariant { public ushort Type; public ushort Reserved1; public ushort Reserved2; public ushort Reserved3; public IntPtr Value; public IntPtr Extra; }
  [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IPropertyStore {
    void GetCount(out uint count);
    void GetAt(uint index, out PropertyKey key);
    void GetValue(ref PropertyKey key, out PropVariant value);
    void SetValue(ref PropertyKey key, ref PropVariant value);
    void Commit();
  }
  [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant value);
  // Sets System.AppUserModel.ID on an existing shortcut file.
  public static void SetAppUserModelId(string path, string id) {
    object link = new ShellLink();
    ((IPersistFile)link).Load(path, 2); // STGM_READWRITE
    PropertyKey key = new PropertyKey();
    key.FormatId = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
    key.PropertyId = 5;
    PropVariant value = new PropVariant();
    value.Type = 31; // VT_LPWSTR
    value.Value = Marshal.StringToCoTaskMemUni(id);
    try {
      ((IPropertyStore)link).SetValue(ref key, ref value);
      ((IPropertyStore)link).Commit();
    } finally { PropVariantClear(ref value); }
    ((IPersistFile)link).Save(path, true);
  }
}
"@

New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($Path)
$link.TargetPath = $Target
$link.WorkingDirectory = Split-Path $Target
$link.Save()
[ShortcutWriter]::SetAppUserModelId($Path, $AppId)
Write-Host "Wrote $Path for $AppId"
