# e2e_smoke.ps1 — full knockout lifecycle against the release binary.
#
# Runs in a temp dir: normalize -> plan -> duel (with a mid-loop "crash"
# resume) -> fit -> Python bt.py parity on the same votes -> greedy batch ->
# frames on a real video. Every check prints ok/FAIL; exit 1 if any fails.
#
# usage: pwsh -File knockout\scripts\e2e_smoke.ps1 [-Video <path>]

[CmdletBinding()]
param(
    [string]$Video = "C:\Users\Kai Yung\.orca\bots\comfyui\tf4_r040_sample.mp4"
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root "target\release\knockout.exe"
$pyBt = "C:\Users\Kai Yung\.orca\bots\comfyui\skills\visual-knockout\scripts\bt.py"

if (-not (Test-Path $exe)) {
    cargo build --release --manifest-path (Join-Path $root "Cargo.toml") | Out-Null
}

$d = Join-Path $env:TEMP "ko_e2e"
Remove-Item $d -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $d | Out-Null
Set-Location $d

$script:fails = 0
function Check($name, $ok, $detail = "") {
    if ($ok) { "  ok   $name" } else { $script:fails++; "  FAIL $name  $detail" }
}

# --- candidates: three tell-tale labels, three different pixel counts ---
Add-Type -AssemblyName System.Drawing
function New-Png($path, $w, $h) {
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.Clear([System.Drawing.Color]::FromArgb(40, 90, 140))
    $g.FillEllipse([System.Drawing.Brushes]::Orange, 20, 20, ($w / 3), ($h / 3))
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}
New-Png "$d\sr.png" 1920 1080
New-Png "$d\gear_a.png" 1400 1400
New-Png "$d\gear_b.png" 900 1600

@'
{"candidates": [
  {"label": "sr", "images": ["sr.png"]},
  {"label": "gear_a", "images": ["gear_a.png"]},
  {"label": "gear_b", "images": ["gear_b.png"]}
]}
'@ | Set-Content "$d\entries.json" -Encoding utf8

"== normalize =="
& $exe normalize entries.json --out normalized
$ne = Get-Content "$d\normalized\entries.json" -Raw | ConvertFrom-Json
Check "entries rewritten" ($ne.candidates.Count -eq 3)
$px = foreach ($c in $ne.candidates) {
    $im = [System.Drawing.Image]::FromFile((Resolve-Path $c.images[0]).Path)
    $p = $im.Width * $im.Height; $im.Dispose(); $p
}
Check "every image within budget" (($px | Where-Object { $_ -gt 589824 }).Count -eq 0) ($px -join ",")

"== plan =="
& $exe plan normalized\entries.json --out schedule.jsonl --key key.json
Check "3 games scheduled" ((Get-Content schedule.jsonl).Count -eq 3)

"== duel =="
$n0 = & $exe duel --next | ConvertFrom-Json
Check "--next game 0 order XY" ($n0.game -eq 0 -and $n0.next_order -eq "XY")
Check "blind: no candidate labels in --next" (
    -not ($n0 | ConvertTo-Json -Depth 6 | Select-String -Pattern '"sr"|gear_a|gear_b'))
& $exe duel --vote 0 X | Out-Null
$s1 = & $exe duel --status | ConvertFrom-Json
Check "--status mid-loop" ($s1.judged -eq 1 -and $s1.confirmed -eq 0 -and $s1.next.game -eq 0)
# "crash": fresh process, resume mid-game
$n1 = & $exe duel --next | ConvertFrom-Json
Check "resume mid-game (0/YX)" ($n1.game -eq 0 -and $n1.next_order -eq "YX")
$v0 = & $exe duel --vote 0 Y | ConvertFrom-Json
Check "disagreement -> TIE confirmed" ($v0.confirmed -eq "TIE")
& $exe duel --vote 1 X | Out-Null
$v1 = & $exe duel --vote 1 X | ConvertFrom-Json
Check "same side both orders -> confirmed" ($v1.confirmed -eq "X1")
& $exe duel --vote 2 X | Out-Null
& $exe duel --vote 2 X | Out-Null
$nDone = & $exe duel --next | ConvertFrom-Json
Check "--next done" ($nDone.done -eq $true -and $nDone.confirmed -eq 3)

"== fit =="
& $exe fit votes.jsonl --key key.json --json fit.json --strengths theta.json | Tee-Object mine_table.txt | Out-Null
& python $pyBt votes.jsonl --key key.json --json py_fit.json | Tee-Object py_table.txt | Out-Null
$tm = (Get-Content mine_table.txt) -join "`n"
$tp = (Get-Content py_table.txt) -join "`n"
Check "table byte-parity with bt.py" ($tm -eq $tp) "Rust:`n$tm`nPython:`n$tp"
$fa = Get-Content fit.json -Raw | ConvertFrom-Json
$fb = Get-Content py_fit.json -Raw | ConvertFrom-Json
function MapStr($m) { ($m.PSObject.Properties | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join "," }
Check "theta parity" ((MapStr $fa.theta) -eq (MapStr $fb.theta))
Check "se parity" ((MapStr $fa.se) -eq (MapStr $fb.se))
Check "games parity" ((MapStr $fa.games) -eq (MapStr $fb.games))
Check "decision parity" ($fa.decision -eq $fb.decision) "Rust: $($fa.decision) / Py: $($fb.decision)"
Check "next_pair parity" (($fa.next_pair -join ",") -eq ($fb.next_pair -join ","))
if ($fa.top_gap) {
    Check "top_gap parity" ($fa.top_gap.gap -eq $fb.top_gap.gap -and $fa.top_gap.se_gap -eq $fb.top_gap.se_gap -and $fa.top_gap.z -eq $fb.top_gap.z)
} else { Check "top_gap parity (none)" ($null -eq $fb.top_gap) }
$ranking = foreach ($r in $fa.ranking) { "$($r.rank):$($r.label):$($r.ci -join '/')" }
$rankingPy = foreach ($r in $fb.ranking) { "$($r.rank):$($r.label):$($r.ci -join '/')" }
Check "ranking parity" (($ranking -join " ") -eq ($rankingPy -join " "))

"== greedy batch =="
& $exe plan normalized\entries.json --out g.jsonl --key gk.json --mode greedy --strengths theta.json
Check "greedy covers every pair" ((Get-Content g.jsonl).Count -eq 3)

"== frames (real video) =="
if (Test-Path $Video) {
    & $exe frames $Video --times 1.0,2.5 --out fr --entries fr_entries.json
    $fr = Get-ChildItem "$d\fr" -Recurse -Filter *.png
    Check "2 frames extracted" ($fr.Count -eq 2)
    $fe = Get-Content "$d\fr_entries.json" -Raw | ConvertFrom-Json
    Check "entries label = video stem" ($fe.candidates[0].label -eq (Get-Item $Video).BaseName)
    Check "frames in opaque dir 00" ($fr[0].Directory.Name -eq "00")
} else {
    "  skip (no video at $Video)"
}

""
if ($script:fails -eq 0) { "ALL CHECKS PASSED" } else { "$($script:fails) CHECK(S) FAILED" }
exit $script:fails