// LocalTorrent starter rules: Office macros.

rule Office_AutoExec_Macro
{
    meta:
        severity = "suspicious"
        description = "Office file or VBA project with a macro that runs automatically when the document is opened or closed (AutoOpen, Document_Open, Workbook_Open, ...)."
    strings:
        $a1 = "AutoOpen" nocase
        $a2 = "Auto_Open" nocase
        $a3 = "Document_Open" nocase
        $a4 = "Workbook_Open" nocase
        $a5 = "AutoExec" nocase
        $a6 = "AutoClose" nocase
        $a7 = "Document_Close" nocase
    condition:
        uint32be(0) == 0xD0CF11E0 and any of them
}

rule Office_OOXML_With_Macros
{
    meta:
        severity = "low"
        description = "Office document contains a VBA macro project (vbaProject.bin). Macros can run code; enable them only if you trust the source."
    strings:
        $n = "vbaProject.bin" nocase
    condition:
        uint32be(0) == 0x504B0304 and $n
}
