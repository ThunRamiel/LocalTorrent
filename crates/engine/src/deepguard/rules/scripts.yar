// LocalTorrent starter rules: script droppers. Patterns, not samples.

rule PowerShell_Encoded_Command
{
    meta:
        severity = "suspicious"
        description = "Contains a PowerShell command line with a Base64-encoded command, a common way to hide what a script really does."
    strings:
        $ps = "powershell" nocase
        $enc = /\s-e(nc(odedcommand)?)?\s+[A-Za-z0-9+\/=]{40,}/ nocase
    condition:
        $ps and $enc
}

rule PowerShell_Download_And_Execute
{
    meta:
        severity = "suspicious"
        description = "Script downloads content from the internet and runs it directly in memory (download plus Invoke-Expression or Base64 decoding)."
    strings:
        $dl1 = "DownloadString" nocase
        $dl2 = "DownloadData" nocase
        $dl3 = "Invoke-WebRequest" nocase
        $dl4 = "Net.WebClient" nocase
        $ex1 = "Invoke-Expression" nocase
        $ex2 = /[|;(\s]iex[\s(]/ nocase
        $b64 = "FromBase64String" nocase
    condition:
        any of ($dl*) and (any of ($ex*) or $b64)
}

rule Script_Obfuscated_CharCodes
{
    meta:
        severity = "suspicious"
        description = "Script assembles code from many character codes (fromCharCode / Chr) and has an execution call, a typical obfuscation in JavaScript or VBScript droppers."
    strings:
        $f = "fromCharCode" nocase
        $c = /\bchrw?\(\s*\d{1,3}\s*\)/ nocase
        $e1 = "eval(" nocase
        $e2 = "Execute" nocase
        $e3 = "WScript.Shell" nocase
        $e4 = "ActiveXObject" nocase
    condition:
        (#f > 10 or #c > 50) and any of ($e*)
}

rule WSH_Downloader
{
    meta:
        severity = "suspicious"
        description = "Windows Script Host script that can run programs and download or write files (WScript.Shell with an HTTP or stream object)."
    strings:
        $sh = "WScript.Shell" nocase
        $n1 = "MSXML2.XMLHTTP" nocase
        $n2 = "WinHttp.WinHttpRequest" nocase
        $n3 = "ADODB.Stream" nocase
    condition:
        $sh and any of ($n*)
}

rule HTML_Application
{
    meta:
        severity = "suspicious"
        description = "HTML Application (HTA). When opened it runs with the full rights of your user account, unlike a web page."
    strings:
        $hta = "<hta:application" nocase
    condition:
        $hta
}
