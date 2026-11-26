// LocalTorrent starter rules: Windows shortcuts.

rule Windows_Shortcut_LNK
{
    meta:
        severity = "suspicious"
        description = "Windows shortcut (LNK). A shortcut can start any command when opened and is rarely a legitimate part of a download."
    condition:
        uint32(0) == 0x0000004C and uint32(4) == 0x00021401
}
