# Presses a key combination given as virtual-key codes, in hex, e.g. "AD" (volume mute)
# or "5B" "56" (Win+V). Keys go down in order and come up in reverse.
param([Parameter(ValueFromRemainingArguments = $true)][string[]]$Keys)

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class JarvisKeys {
    [DllImport("user32.dll")]
    static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    public static void Press(byte[] keys) {
        foreach (byte k in keys) keybd_event(k, 0, 0, UIntPtr.Zero);
        for (int i = keys.Length - 1; i >= 0; i--) keybd_event(keys[i], 0, 2, UIntPtr.Zero);
    }
}
"@

[byte[]]$codes = $Keys | ForEach-Object { [Convert]::ToByte($_, 16) }
[JarvisKeys]::Press($codes)
