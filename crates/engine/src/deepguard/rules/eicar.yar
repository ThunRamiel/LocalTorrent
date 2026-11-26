// LocalTorrent starter rules (own work, Apache-2.0 like the rest of the repo).
// Metadata contract: every rule has `severity` = "low" | "suspicious" | "high" and a
// plain-language `description` that the UI shows. Only "high" rules make a file Malicious.

// The EICAR string is written as hex in two parts so neither this file nor the binary that
// embeds it contains the test string; antivirus software would otherwise remove them.
rule EICAR_Test_File
{
    meta:
        severity = "high"
        description = "EICAR antivirus test file. It is harmless by design, but every antivirus reports it, so it is treated as a detection."
    strings:
        $p1 = { 58 35 4f 21 50 25 40 41 50 5b 34 5c 50 5a 58 35 34 28 50 5e 29 37 43 43 29 37 7d 24 }
        $p2 = { 45 49 43 41 52 2d 53 54 41 4e 44 41 52 44 2d 41 4e 54 49 56 49 52 55 53 2d 54 45 53 54 2d 46 49 4c 45 21 24 48 2b 48 2a }
    condition:
        filesize < 256 and $p1 at 0 and $p2 at 28
}
