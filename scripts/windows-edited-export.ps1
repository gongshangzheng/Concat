#Requires -Version 5.1
<#
.SYNOPSIS
    An export of an *edited* project on Windows: a Chinese title, a real effect
    and one trim on the timeline, exported through the API, then measured.

.DESCRIPTION
    docs/windows-build.md says plainly that `concat.exe --smoke-export <clip>`
    was run and wrote a correct file, but that the clip was one fixture with no
    text, no effect and no Chinese speech in it: "An export of an edited
    project, with effects and titles on the timeline, was not made." This
    script makes that export and measures it.

    One run does this, in order:

      1. material   a 20 s carrier: FFmpeg's `testsrc2` picture at -Width x
                    -Height / -Rate, with the repository's Chinese read-aloud
                    (`experiments/model-ab/fixtures/sample.wav`, 20.000 s,
                    16 kHz mono) as its sound. This machine's FFmpeg is the
                    LGPL shared build, which has no libx264/libx265, so the file
                    is written with libopenh264, which requires even dimensions.
      2. project    `project.create` at the same frame and rate, `media.import`
                    and `addClipAtFirstFree`: the carrier on the timeline.
      3. edit       one trim (`trimClip`, the clip's tail, -TrimSeconds), one
                    Chinese title (`addTextClip`), and one real effect package
                    (`updateClip`'s `videoEffects`, the id taken from
                    `catalogue.list` - never invented here).
      4. bounds     `clips.bounds` for where the title's ink is painted, in
                    fractions of the frame, turned into a pixel rectangle.
      5. export     three versions of that one timeline, each through
                    `export.run` and `export.done`:
                      full    title + effect   (exported twice, for determinism)
                      titled  title only        (the effect taken off)
                      plain   neither           (the control)
      6. verify     `ffprobe` on the full export: length against the project's
                    own timeline length (+/- 1 frame), frame size, h264,
                    yuv420p, over 102400 bytes, with the exact byte count and
                    sha256 printed.
      7. evidence   the edit is measured, not taken on the export's word.
                    Frames at the same instants are pulled out of the three
                    exports and compared pixel by pixel:
                      titled vs plain  -> the title's ink, inside the rectangle
                                          `clips.bounds` predicted, and nothing
                                          outside it;
                      full vs titled   -> the effect changed the picture.
                    The control difference (full vs plain) is reported too.

    Each step prints one line:

      [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value>  t=<seconds>

    and the last line is `[RESULT] stated=PASS|FAIL skipped=N t=<seconds>`.
    Exit codes, the same as experiments/e2e/run.ps1: 0 every step passed; 1 at
    least one FAIL; 2 nothing failed but something was not measured. A SKIP is
    always explicit and always says why: it is never a silent pass. Every step
    of the run is on the page before the RESULT line: one that could not record
    its own decision is recorded as a FAIL saying so, because a step that
    disappears reads as a step that passed.

    The evidence's root is .NET's SHA256, not `Get-FileHash`: that cmdlet comes
    from a module, and in a bare child shell it is not there - the very number
    every criterion rests on would fail with a CommandNotFoundException. When
    the tool that reads the hash is missing anyway, the step that needed it ends
    FAIL with the reason, the steps behind it end SKIP, and the run exits 1.

    Every file this writes lands under -Out, which defaults to a fresh folder
    in D:\concat-deps, outside the repository. Nothing large is written into
    the repository, and nothing here is cleaned up.

    Why `trimClip` and not `editorial.cut`: this is one deliberate cut of a
    known length, the way dragging a clip's tail is, and `trimClip` takes
    exactly -TrimSeconds so the timeline length is arithmetic (20 - 2 = 18 s)
    and the +/- 1 frame criterion has a number to be measured against.
    `editorial.cut` derives its cuts from a transcript and an envelope and is
    already measured end to end by experiments/e2e/run.ps1; repeating it here
    would measure 2.2's subject rather than this one's.

.PARAMETER Out
    Where every file lands. Default: D:\concat-deps\export-run-<yyyyMMdd-HHmmss>.

.PARAMETER ConcatCli
    The CLI that speaks the API on stdin. Default: <repo>\src\target\quick\concat-cli.exe.

.PARAMETER SourceWav
    The Chinese read-aloud the carrier's sound is taken from.
    Default: <repo>\experiments\model-ab\fixtures\sample.wav.

.PARAMETER SourceSeconds
    How long the carrier is. Default: 20 (the fixture's own length).

.PARAMETER TrimSeconds
    Seconds taken off the clip's tail by the one trim. Default: 2.

.PARAMETER Width
    The carrier's and the project's width; even, because libopenh264 requires
    it. Default: 640.

.PARAMETER Height
    The same down. Default: 360.

.PARAMETER Rate
    Frames a second. Default: 30.

.PARAMETER Title
    The title's words, a title in Chinese by default (the words are written as
    code points in this file, so a Windows PowerShell 5.1 reading the file as
    the console's code page cannot mangle them).

.PARAMETER EffectId
    A catalogue id to use instead of picking one. When empty, the first
    `catalogue.list` package of kind "effect" whose name suggests a visible
    whole-frame change is taken, preferring vignette, blur, glow, grain,
    pixelate, sharpen, chromatic and vhs, and one of its numeric knobs is
    pushed to its end stop so the change cannot be invisible.

.PARAMETER Crf
    Constant rate factor for the export. Default: 20.

.PARAMETER Preset
    The encoder preset name. Default: medium.

.PARAMETER TimeoutSec
    How long one wait may take: a call's reply, or the export's events.
    Default: 900.

.PARAMETER Json
    Where the machine-readable per-step result goes. Default: <-Out>\steps.json.

.PARAMETER BreakEvidenceTool
    Makes the sha256 routine fail the way `Get-FileHash` failed in a shell whose
    modules did not load, so the failure path can be run and read: the step that
    first needs a hash (material) has to end FAIL with the reason, not vanish.
    Nothing else changes, and no file is written before that step.

.PARAMETER Help
    Print this usage and stop.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-edited-export.ps1 -Help

.EXAMPLE
    . D:\concat-deps\build-env.ps1
    $env:PATH = (@("$env:FFMPEG_DIR\bin") + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-edited-export.ps1

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-edited-export.ps1 -Out D:\concat-deps\run2 -Crf 18
#>
[CmdletBinding()]
param(
    [string] $Out = '',
    [string] $ConcatCli = '',
    [string] $SourceWav = '',
    [int] $SourceSeconds = 20,
    [double] $TrimSeconds = 2.0,
    [int] $Width = 640,
    [int] $Height = 360,
    [int] $Rate = 30,
    [string] $Title = '',
    [string] $EffectId = '',
    [string] $Ffmpeg = '',
    [string] $Ffprobe = '',
    [int] $Crf = 20,
    [string] $Preset = 'medium',
    [int] $TimeoutSec = 900,
    [string] $Json = '',
    [switch] $BreakEvidenceTool,
    [switch] $Help
)

# A native command's failure is read and judged here, never thrown: every
# command's output is inspected explicitly.
$ErrorActionPreference = 'Continue'
$script:BreakEvidenceTool = [bool]$BreakEvidenceTool

# concat-doc's tick: 705,600,000 to the second, in every project file.
$script:Ticks = 705600000
$script:FfmpegBin = 'D:\concat-deps\ffmpeg\bin'
# The Chinese title, as code points: a Windows PowerShell 5.1 reading this file
# as the console's code page would turn a literal into mojibake, and the whole
# point of the title is that it is Chinese.
$script:DefaultTitle = -join @(
    [char]0x7F16, # bian
    [char]0x8F91, # ji
    [char]0x5BFC, # dao
    [char]0x51FA, # chu
    [char]0x5B9E, # shi
    [char]0x6D4B
)              # ce
$script:ShortSha256 = '8525e2b95a491ea7387d74c6958c4e5019154dbdb97a32f6f80e3bd863f90db9'

function Show-Usage {
    Write-Host @'
windows-edited-export.ps1 - an export of an edited project, measured

  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-edited-export.ps1 [-Options]

  -Out <dir>          default: D:\concat-deps\export-run-<yyyyMMdd-HHmmss> (never cleaned up)
  -ConcatCli <path>   default: <repo>\src\target\quick\concat-cli.exe
  -SourceWav <path>   default: <repo>\experiments\model-ab\fixtures\sample.wav
  -SourceSeconds <n>  default: 20 (the fixture's own length)
  -TrimSeconds <n>    default: 2 (the one trim, off the clip's tail)
  -Width <n>          default: 640  (even: libopenh264 requires it)
  -Height <n>         default: 360
  -Rate <n>           default: 30
  -Title <text>       default: a Chinese title (baked in as code points)
  -EffectId <id>      default: picked from catalogue.list (kind "effect")
  -Crf <n>            default: 20
  -Preset <name>      default: medium
  -TimeoutSec <n>     default: 900 (one wait)
  -Json <path>        default: <-Out>\steps.json
  -BreakEvidenceTool  make the sha256 routine fail as a missing Get-FileHash does,
                      to read the failure path: material ends FAIL with the reason
  -Help               this text

  Steps: material, project, edit, bounds, export, verify, evidence.
  Each prints [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value> t=<s>;
  the last line is [RESULT] stated=PASS|FAIL skipped=N t=<s>.
  Exit codes: 0 all passed, 1 a FAIL, 2 nothing failed but a step was skipped.
  Every step is on the page before the RESULT line, even one that could not
  record itself (it ends FAIL saying so), and the hashes come from .NET rather
  than from `Get-FileHash`, which a bare shell may not have.

  The export is made three times from one timeline - title+effect, title only,
  neither - so that "the title is on screen" and "the effect changes the
  picture" are each a pixel measurement against a frame that differs in that
  one thing, plus the control export the criterion asks for.
'@
}

# ----- what was measured, for the JSON and the report ----------------------

$script:Steps = New-Object System.Collections.Generic.List[object]
$script:Printed = @{}
$script:Notes = New-Object System.Collections.Generic.List[string]
$script:Meta = [ordered]@{}
$script:RunSeconds = 0.0

function Write-Note {
    param([string] $Message)
    $script:Notes.Add($Message)
    Write-Host "[NOTE] $Message"
}

function Format-Id {
    param([string] $Id)
    if ($null -eq $Id) { return '' }
    if ($Id.Length -le 8) { return $Id }
    return $Id.Substring(0, 8)
}

function Format-Seconds {
    param($Value)
    $number = 0.0
    if ($null -ne $Value) {
        try { $number = [double]$Value } catch { $number = 0.0 }
    }
    return $number.ToString('0.000', [System.Globalization.CultureInfo]::InvariantCulture)
}

function Format-Number {
    param($Value, [string] $Format = '0.00')
    $number = 0.0
    if ($null -ne $Value) {
        try { $number = [double]$Value } catch { $number = 0.0 }
    }
    return $number.ToString($Format, [System.Globalization.CultureInfo]::InvariantCulture)
}

# A sha256 as a detail line quotes it, or a word where there is none: every
# place that prints one has to survive the evidence tool having failed, and a
# null dotted into a format string is what took a step off the page once
# already (InvokeMethodOnNull, and no [STEP] line at all).
function Format-Hash {
    param($Hash, [int] $Length = 16)
    if ($null -eq $Hash) { return '(no hash)' }
    $text = [string]$Hash
    if ($text.Length -eq 0) { return '(no hash)' }
    if ($Length -gt 0 -and $text.Length -gt $Length) { return $text.Substring(0, $Length) }
    return $text
}

# One step's record, and the line it prints. It may never throw and may never
# lose a step: a step that is not on the page is worse than a red one, because a
# reader takes its absence for a step that passed. So the detail is coerced to
# text whatever arrived (a null used to be able to take the whole record with
# it), and any failure inside this function is itself recorded as a FAIL naming
# the exception rather than escaping to the caller.
function Add-Step {
    param(
        [string] $Name,
        [string] $Status,
        $Detail = '',
        $Seconds = 0.0,
        $Numbers = $null
    )
    $text = ''
    $secondsText = '0.000'
    try {
        if ($null -ne $Detail) { $text = [string]$Detail }
    } catch {
        $text = '<the detail could not be turned into text: ' + $_.Exception.Message + '>'
    }
    if ($null -ne $Seconds) {
        try { $secondsText = Format-Seconds ([double]$Seconds) } catch { $secondsText = '0.000' }
    }
    $statusText = if ($Status) { [string]$Status } else { 'FAIL' }
    if ($null -eq $Numbers) {
        try { $Numbers = [ordered]@{} } catch { $Numbers = $null }
    }
    $record = $null
    try {
        $record = [pscustomobject]@{
            name    = [string]$Name
            status  = $statusText
            detail  = $text
            seconds = $secondsText
            numbers = $Numbers
        }
    } catch {
        $record = [pscustomobject]@{
            name    = [string]$Name
            status  = 'FAIL'
            detail  = ('this step could not be recorded: ' + $_.Exception.Message)
            seconds = $secondsText
            numbers = $null
        }
    }
    # One record a step: a step decided twice (once in the branch that failed,
    # once by the guard after it) must not be counted twice in the RESULT line.
    $at = -1
    try {
        for ($index = 0; $index -lt $script:Steps.Count; $index++) {
            if ($script:Steps[$index].name -eq $record.name) { $at = $index; break }
        }
        if ($at -ge 0) { $script:Steps[$at] = $record } else { $script:Steps.Add($record) }
    } catch {
        Write-Host ("[ERROR] the step '{0}' could not be added to the record: {1}" -f $record.name, $_.Exception.Message)
        return
    }
    if ($at -lt 0 -or $script:Printed[$record.name] -ne $record.status) {
        $script:Printed[$record.name] = $record.status
        try { Write-Host ("[STEP] {0} {1} {2}  t={3}" -f $record.name, $record.status, $record.detail, $record.seconds) }
        catch { Write-Host ("[STEP] {0} {1} (its line could not be printed)  t={2}" -f $record.name, $record.status, $record.seconds) }
    }
}

function Get-StepStatus {
    param([string] $Name)
    foreach ($step in $script:Steps) {
        if ($step.name -eq $Name) { return $step.status }
    }
    return 'MISSING'
}

# Why two exports of one timeline are not the same bytes, named rather than
# guessed: where the first byte they disagree on is, and the format tags
# ffprobe reads out of each, which is where a creation time would sit.
function Get-Difference {
    param([string] $Left, [string] $Right)
    $lines = New-Object System.Collections.Generic.List[string]
    $a = [System.IO.File]::ReadAllBytes($Left)
    $b = [System.IO.File]::ReadAllBytes($Right)
    $lines.Add(("sizes {0} B and {1} B" -f $a.Length, $b.Length))
    $shortest = [Math]::Min($a.Length, $b.Length)
    $at = -1
    for ($index = 0; $index -lt $shortest; $index++) {
        if ($a[$index] -ne $b[$index]) { $at = $index; break }
    }
    if ($at -ge 0) {
        $context = ($a[[Math]::Max(0, $at - 12)..[Math]::Min($a.Length - 1, $at + 11)] | ForEach-Object { $_.ToString('x2') }) -join ' '
        $other = ($b[[Math]::Max(0, $at - 12)..[Math]::Min($b.Length - 1, $at + 11)] | ForEach-Object { $_.ToString('x2') }) -join ' '
        $lines.Add(("the first differing byte is {0} of {1}; first file has ... {2} ..., second ... {3} ..." -f $at, $shortest, $context, $other))
    } else {
        $lines.Add(("the first {0} bytes agree and only the lengths differ" -f $shortest))
    }
    $tagsLeft = (@(Get-Lines (Invoke-Ffprobe -Entries 'format_tags' -Format 'default=noprint_wrappers=1' -Extra @() -File $Left).Out) -join '; ')
    $tagsRight = (@(Get-Lines (Invoke-Ffprobe -Entries 'format_tags' -Format 'default=noprint_wrappers=1' -Extra @() -File $Right).Out) -join '; ')
    $lines.Add(("format tags: first [{0}], second [{1}]" -f $tagsLeft, $tagsRight))
    if ($tagsLeft -ne $tagsRight) { $lines.Add('the format tags differ - a creation time or an encoder tag written per run is the usual cause') }
    return ($lines -join '; ')
}

# ----- native commands -----------------------------------------------------

# One argument per array element, quoted the way CreateProcess reads them back.
function ConvertTo-ArgumentLine {
    param([string[]] $Arguments)
    $parts = foreach ($argument in $Arguments) {
        if ($argument -eq '') { '""' }
        elseif ($argument -match '[\s"]') { '"' + ($argument -replace '(\\*)"', '$1$1\"') + '"' }
        else { $argument }
    }
    return ($parts -join ' ')
}

# Runs a program and returns its exit code and both streams as text. Nothing is
# thrown. The streams are decoded as UTF-8 explicitly: this console's code page
# would turn a Chinese reply read back from the API into mojibake, and the
# report quotes that text.
function Invoke-Process {
    param(
        [string] $Exe,
        [string[]] $Arguments,
        [int] $TimeoutSec = 600,
        [string] $WorkingDirectory = ''
    )
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = ConvertTo-ArgumentLine -Arguments $Arguments
    if ($WorkingDirectory) { $psi.WorkingDirectory = $WorkingDirectory }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    foreach ($name in @('StandardOutputEncoding', 'StandardErrorEncoding')) {
        if ($null -ne $psi.PSObject.Properties[$name]) {
            $psi.$name = New-Object System.Text.UTF8Encoding $false
        }
    }
    $proc = [System.Diagnostics.Process]::Start($psi)
    try { $proc.StandardInput.Close() } catch { }
    $outTask = $proc.StandardOutput.ReadToEndAsync()
    $errTask = $proc.StandardError.ReadToEndAsync()
    $timedOut = $false
    if (-not $proc.WaitForExit($TimeoutSec * 1000)) {
        $timedOut = $true
        try { $proc.Kill() } catch { }
        [void]$proc.WaitForExit(10000)
    }
    $out = ''
    $err = ''
    if ($outTask.Wait(10000)) { $out = $outTask.Result }
    if ($errTask.Wait(10000)) { $err = $errTask.Result }
    return [pscustomobject]@{
        Exit     = $(if ($timedOut) { -1 } else { $proc.ExitCode })
        Out      = $out
        Err      = $err
        TimedOut = $timedOut
    }
}

# The sha256 of a file's bytes, from the framework rather than from a
# cmdlet: `Get-FileHash` is a command the PowerShell module system has to load,
# and in a bare child shell (`powershell -NoProfile -File`, `$PSModulePath` cut
# down, no auto-loading) it is simply not there - a CommandNotFoundException,
# and with it every number this script's evidence rests on. SHA256.Create() is
# part of .NET itself and is there wherever PowerShell runs. `ComputeHash` reads
# the stream in its own chunks, so a large export costs no more memory than a
# small one.
#
# -BreakEvidenceTool makes this function fail the way the cmdlet was missing, so
# the failure path itself can be run and read rather than argued about.
function Get-Sha256 {
    param([string] $Path)
    if ($script:BreakEvidenceTool) {
        throw [System.Management.Automation.CommandNotFoundException]::new(
            "The term 'Get-FileHash' is not recognized as the name of a cmdlet, function, script file, or operable program. (simulated by -BreakEvidenceTool: the sha256 of '$Path' cannot be taken)")
    }
    if (-not [System.IO.File]::Exists($Path)) {
        throw [System.IO.FileNotFoundException]::new("no such file: $Path")
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $builder = New-Object System.Text.StringBuilder
        foreach ($byte in $sha.ComputeHash($stream)) { [void]$builder.Append($byte.ToString('x2')) }
        return $builder.ToString()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Get-Lines {
    param([string] $Text)
    return @($Text -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 })
}

# A file's size in bytes, from .NET for the same reason the hash is: the number
# a criterion is checked against comes from the framework, not from a cmdlet a
# bare child shell may not have loaded.
function Get-Bytes {
    param([string] $Path)
    if (-not [System.IO.File]::Exists($Path)) { return 0 }
    return ([System.IO.FileInfo]::new($Path)).Length
}

# ----- ffprobe -------------------------------------------------------------

function Invoke-Ffprobe {
    param([string[]] $Entries, [string] $Format, [string[]] $Extra, [string] $File)
    $arguments = @('-v', 'error') + $Extra + @('-show_entries', $Entries, '-of', $Format, $File)
    return (Invoke-Process -Exe $script:Ffprobe -Arguments $arguments -TimeoutSec 120)
}

function Get-MediaSummary {
    param([string] $File)
    $summary = [ordered]@{
        path     = $File
        size     = 0
        seconds  = -1.0
        video    = ''
        audio    = ''
        rate     = 0
        channels = 0
        codec    = ''
        pix_fmt  = ''
        width    = 0
        height   = 0
        frames   = 0
        ok       = $false
    }
    if (-not [System.IO.File]::Exists($File)) { return [pscustomobject]$summary }
    $summary.size = Get-Bytes -Path $File
    $duration = Invoke-Ffprobe -Entries 'format=duration' -Format 'default=noprint_wrappers=1:nokey=1' -Extra @() -File $File
    if ($duration.Exit -eq 0) {
        $parsed = 0.0
        $text = (@(Get-Lines $duration.Out) | Select-Object -First 1)
        if ($text -and [double]::TryParse($text.Trim(), [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$parsed)) {
            $summary.seconds = $parsed
        }
    }
    $video = Invoke-Ffprobe -Entries 'stream=codec_name,width,height,pix_fmt,nb_frames' -Format 'csv=p=0' -Extra @('-select_streams', 'v:0') -File $File
    $videoLine = (@(Get-Lines $video.Out) | Select-Object -First 1)
    if ($videoLine) {
        $summary.video = $videoLine.Trim()
        $fields = $summary.video -split ','
        if ($fields.Count -ge 4) {
            $summary.codec = $fields[0]
            $width = 0
            $height = 0
            if ([int]::TryParse($fields[1], [ref]$width)) { $summary.width = $width }
            if ([int]::TryParse($fields[2], [ref]$height)) { $summary.height = $height }
            $summary.pix_fmt = $fields[3]
        }
        if ($fields.Count -ge 5) {
            $frames = 0
            if ([int]::TryParse($fields[4], [ref]$frames)) { $summary.frames = $frames }
        }
    }
    $audio = Invoke-Ffprobe -Entries 'stream=codec_name,sample_rate,channels' -Format 'csv=p=0' -Extra @('-select_streams', 'a:0') -File $File
    $audioLine = (@(Get-Lines $audio.Out) | Select-Object -First 1)
    if ($audioLine) {
        $summary.audio = $audioLine.Trim()
        $fields = $summary.audio -split ','
        if ($fields.Count -ge 3) {
            $rate = 0
            $channels = 0
            if ([int]::TryParse($fields[1], [ref]$rate)) { $summary.rate = $rate }
            if ([int]::TryParse($fields[2], [ref]$channels)) { $summary.channels = $channels }
        }
    }
    # `ok` is "this file was probed and has a length", not "it has a picture":
    # the read-aloud the carrier's sound comes from is a `.wav`, and a file with
    # no video stream still has to be measurable here.
    $summary.ok = ($summary.seconds -ge 0)
    return [pscustomobject]$summary
}

# ----- the API session -----------------------------------------------------

function Start-ApiSession {
    param([string] $Exe, [string] $WorkingDirectory)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = 'api'
    $psi.WorkingDirectory = $WorkingDirectory
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    # StandardOutputEncoding and StandardErrorEncoding are .NET Framework's; the
    # stdin one is .NET Core's, so a line is written as ASCII and needs none
    # (see ConvertTo-AsciiJson).
    foreach ($name in @('StandardOutputEncoding', 'StandardErrorEncoding')) {
        if ($null -ne $psi.PSObject.Properties[$name]) {
            $psi.$name = New-Object System.Text.UTF8Encoding $false
        }
    }
    $proc = [System.Diagnostics.Process]::Start($psi)
    # Drained from the start: a filled stderr pipe would block the process.
    $errors = $proc.StandardError.ReadToEndAsync()
    return [pscustomobject]@{
        Process = $proc
        Errors  = $errors
        Events  = New-Object System.Collections.ArrayList
        NextId  = 0
    }
}

function Read-ApiLine {
    param($Session, [int] $TimeoutMs)
    $task = $Session.Process.StandardOutput.ReadLineAsync()
    if (-not $task.Wait($TimeoutMs)) { return $null }
    return $task.Result
}

# A run of JSON text with nothing outside ASCII in it: every other character
# becomes \uXXXX, which is the same JSON and needs no agreement on an encoding
# with the process on the other end of the pipe (PowerShell 5.1's
# ProcessStartInfo has no StandardInputEncoding, so the writer's is the console's
# code page, and a Chinese title would arrive mangled).
function ConvertTo-AsciiJson {
    param([string] $Json)
    $ascii = New-Object System.Text.StringBuilder
    foreach ($character in $Json.ToCharArray()) {
        if ([int]$character -lt 128) { [void]$ascii.Append($character) }
        else { [void]$ascii.AppendFormat('\u{0:x4}', [int]$character) }
    }
    return $ascii.ToString()
}

# One call: its reply with this call's id, or $null when no reply came in time.
# Events seen on the way are kept in $Session.Events.
#
# -Depth 100: the default of 2 turns the batch inside an editorial plan into
# "System.Object[]", which edit.apply then refuses. Here it is the effect
# chain's parameter map and the title's runs that would be flattened.
function Invoke-Api {
    param(
        $Session,
        [string] $Method,
        $Params = $null,
        [int] $TimeoutMs = 60000
    )
    $Session.NextId = $Session.NextId + 1
    $id = $Session.NextId
    $call = [ordered]@{ jsonrpc = '2.0'; id = $id; method = $Method }
    if ($null -ne $Params -and @($Params).Count -gt 0) { $call['params'] = $Params }
    $json = $call | ConvertTo-Json -Depth 100 -Compress
    $Session.Process.StandardInput.WriteLine((ConvertTo-AsciiJson $json))
    $Session.Process.StandardInput.Flush()

    $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
    while ((Get-Date) -lt $deadline) {
        $left = [int][Math]::Max(250, ($deadline - (Get-Date)).TotalMilliseconds)
        $line = Read-ApiLine -Session $Session -TimeoutMs $left
        if ($null -eq $line) { return $null }
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $message = $null
        try { $message = $line | ConvertFrom-Json } catch { continue }
        if ($null -eq $message) { continue }
        $hasId = $null -ne $message.PSObject.Properties['id']
        if ($hasId -and $message.id -eq $id) { return $message }
        [void]$Session.Events.Add($message)
    }
    return $null
}

# Reads the session's stdout until the export ends, keeping its progress.
function Wait-Job {
    param($Session, [string] $Job)
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $last = $null
    $frames = 0
    while ((Get-Date) -lt $deadline) {
        $left = [int][Math]::Max(250, ($deadline - (Get-Date)).TotalMilliseconds)
        $line = Read-ApiLine -Session $Session -TimeoutMs $left
        if ($null -eq $line) { break }
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $message = $null
        try { $message = $line | ConvertFrom-Json } catch { continue }
        if ($null -eq $message) { continue }
        $method = $message.PSObject.Properties['method']
        if ($null -ne $method) {
            $name = "$($message.method)"
            if ($name -like 'export.*') {
                if ($null -ne $message.params -and $null -ne $message.params.PSObject.Properties['job'] -and "$($message.params.job)" -eq $Job) {
                    if ($name -eq 'export.done') { return [pscustomobject]@{ Kind = 'done'; Event = $message; Last = $last; Frames = $frames } }
                    if ($name -eq 'export.failed') { return [pscustomobject]@{ Kind = 'failed'; Event = $message; Last = $last; Frames = $frames } }
                }
                if ($name -eq 'export.progress' -and $null -ne $message.params) {
                    $last = $message.params
                    if ($null -ne $last.PSObject.Properties['frame']) { $frames = [int]$last.frame }
                }
                continue
            }
        }
        [void]$Session.Events.Add($message)
    }
    return [pscustomobject]@{ Kind = 'timeout'; Event = $null; Last = $last; Frames = $frames }
}

function Stop-ApiSession {
    param($Session, [int] $TimeoutMs = 120000)
    try { $Session.Process.StandardInput.Close() } catch { }
    if (-not $Session.Process.WaitForExit($TimeoutMs)) {
        try { $Session.Process.Kill() } catch { }
        return [pscustomobject]@{ Exit = -1; Log = 'the process had to be killed'; Killed = $true }
    }
    $log = ''
    if ($Session.Errors.Wait(5000)) { $log = $Session.Errors.Result }
    return [pscustomobject]@{ Exit = $Session.Process.ExitCode; Log = $log; Killed = $false }
}

function Format-ErrorReply {
    param($Reply)
    if ($null -eq $Reply) { return 'no reply' }
    if ($null -eq $Reply.PSObject.Properties['error']) { return 'no error' }
    $code = ''
    if ($null -ne $Reply.error.PSObject.Properties['data'] -and $null -ne $Reply.error.data.PSObject.Properties['code']) {
        $code = "$($Reply.error.data.code)"
    }
    return ("$code " + "$($Reply.error.message)").Trim()
}

function Test-ApiError {
    param($Reply)
    if ($null -eq $Reply) { return $true }
    return ($null -ne $Reply.PSObject.Properties['error'])
}

function Write-LogTail {
    param([string] $Text, [int] $Lines = 10)
    if ([string]::IsNullOrWhiteSpace($Text)) { Write-Host '[LOG] (the engine log was empty)'; return }
    foreach ($line in @(Get-Lines $Text | Select-Object -Last $Lines)) { Write-Host "[LOG] $line" }
}

# The timeline's length in seconds, from the project document a reply carries:
# the furthest end any clip on it reaches.
function Get-TimelineSeconds {
    param($Project)
    $latest = 0.0
    if ($null -ne $Project -and $null -ne $Project.PSObject.Properties['items'] -and $null -ne $Project.items) {
        foreach ($item in $Project.items.PSObject.Properties) {
            $end = ([double]$item.Value.start + [double]$item.Value.len) / $script:Ticks
            if ($end -gt $latest) { $latest = $end }
        }
    }
    return $latest
}

function Get-ClipItem {
    param($Project, [string] $ClipId)
    if ($null -eq $Project -or $null -eq $Project.PSObject.Properties['items']) { return $null }
    $property = $Project.items.PSObject.Properties[$ClipId]
    if ($null -eq $property) { return $null }
    return [pscustomobject]@{
        id     = $ClipId
        start  = [double]$property.Value.start / $script:Ticks
        len    = [double]$property.Value.len / $script:Ticks
        lane   = "$($property.Value.lane)"
        raw    = $property.Value
    }
}

# A text clip's words, as the document holds them: the item's content is a
# choice, and a title's words sit under `title`. The fallback reads the item's
# own JSON, so a build that writes the block under another key still answers
# with the words it holds rather than with an empty string.
function Get-TitleContent {
    param($Item, [string] $Expected)
    if ($null -eq $Item) { return '' }
    if ($null -ne $Item.PSObject.Properties['content'] -and $null -ne $Item.content) {
        $content = $Item.content
        if ($null -ne $content.PSObject.Properties['title'] -and $null -ne $content.title) {
            if ($null -ne $content.title.PSObject.Properties['content']) { return "$($content.title.content)" }
        }
    }
    $json = $Item | ConvertTo-Json -Depth 20 -Compress
    if ($json.Contains($Expected)) { return $Expected }
    if ($json.Contains((ConvertTo-AsciiJson $Expected))) { return $Expected }
    return ''
}

# The package ids of a clip's video effects, as the document holds them: the
# item's `effects`, each entry an instance id (`fx9`), the package it runs
# (`concat.vignette`) and its knobs. The package is what a chain is read by;
# the instance id would say nothing about which effect it is.
function Get-EffectIds {
    param($Item)
    if ($null -eq $Item -or $null -eq $Item.PSObject.Properties['effects']) { return @() }
    return @(@($Item.effects) | ForEach-Object {
            if ($null -ne $_.PSObject.Properties['package'] -and "$($_.package)" -ne '') { "$($_.package)" }
            else { "$($_.id)" }
        })
}

# ----- pixels --------------------------------------------------------------

# A frame as the bytes of its 24-bit pixels, read once so a comparison is a
# loop over bytes rather than two .NET calls a pixel.
function Read-Frame {
    param([string] $Path)
    $bitmap = New-Object System.Drawing.Bitmap $Path
    $width = $bitmap.Width
    $height = $bitmap.Height
    $rectangle = New-Object System.Drawing.Rectangle 0, 0, $width, $height
    $locked = $bitmap.LockBits($rectangle, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $stride = $locked.Stride
    $bytes = New-Object byte[] ($stride * $height)
    [System.Runtime.InteropServices.Marshal]::Copy($locked.Scan0, $bytes, 0, $bytes.Length)
    $bitmap.UnlockBits($locked)
    $bitmap.Dispose()
    return [pscustomobject]@{ Width = $width; Height = $height; Stride = $stride; Bytes = $bytes }
}

# Two frames, pixel by pixel. `Rect` is where a title is expected to be, in
# pixels; the mean absolute difference is reported inside it and outside it,
# and so is the count of pixels that changed by more than `Threshold` (summed
# over the three channels, so 24 means eight a channel). The bounding box is
# the one of the changed pixels *inside* the rectangle: two encodes of the same
# picture disagree in a handful of pixels anywhere - that is what a codec does -
# so a box taken over the whole frame would measure the encoder, not the title.
# The count outside is what says the title did not spill.
function Compare-Frames {
    param($Left, $Right, [hashtable] $Rect = $null, [int] $Threshold = 24)
    $width = [Math]::Min($Left.Width, $Right.Width)
    $height = [Math]::Min($Left.Height, $Right.Height)
    $insideSum = 0.0
    $insideCount = 0
    $outsideSum = 0.0
    $outsideCount = 0
    $insideChanged = 0
    $outsideChanged = 0
    $minX = [int]::MaxValue
    $minY = [int]::MaxValue
    $maxX = -1
    $maxY = -1
    $hasRect = ($null -ne $Rect -and $Rect.w -gt 0 -and $Rect.h -gt 0)
    $leftBytes = $Left.Bytes
    $rightBytes = $Right.Bytes
    for ($y = 0; $y -lt $height; $y++) {
        $rowLeft = $y * $Left.Stride
        $rowRight = $y * $Right.Stride
        $rowInside = $hasRect -and ($y -ge $Rect.y) -and ($y -lt ($Rect.y + $Rect.h))
        for ($x = 0; $x -lt $width; $x++) {
            $index = $rowLeft + $x * 3
            $other = $rowRight + $x * 3
            $difference = [Math]::Abs($leftBytes[$index] - $rightBytes[$other]) +
                [Math]::Abs($leftBytes[$index + 1] - $rightBytes[$other + 1]) +
                [Math]::Abs($leftBytes[$index + 2] - $rightBytes[$other + 2])
            $changed = $difference -gt $Threshold
            if ($rowInside -and $x -ge $Rect.x -and $x -lt ($Rect.x + $Rect.w)) {
                $insideSum += $difference
                $insideCount++
                if ($changed) {
                    $insideChanged++
                    if ($x -lt $minX) { $minX = $x }
                    if ($x -gt $maxX) { $maxX = $x }
                    if ($y -lt $minY) { $minY = $y }
                    if ($y -gt $maxY) { $maxY = $y }
                }
            } else {
                $outsideSum += $difference
                $outsideCount++
                if ($changed) { $outsideChanged++ }
            }
        }
    }
    $insideMean = 0.0
    $outsideMean = 0.0
    if ($insideCount -gt 0) { $insideMean = $insideSum / $insideCount / 3.0 }
    if ($outsideCount -gt 0) { $outsideMean = $outsideSum / $outsideCount / 3.0 }
    return [pscustomobject]@{
        width           = $width
        height          = $height
        insideMean      = $insideMean
        outsideMean     = $outsideMean
        insideChanged   = $insideChanged
        outsideChanged  = $outsideChanged
        insideShare     = $(if ($insideCount -gt 0) { $insideChanged / $insideCount } else { 0.0 })
        outsideShare    = $(if ($outsideCount -gt 0) { $outsideChanged / $outsideCount } else { 0.0 })
        changedShare    = $(if (($width * $height) -gt 0) { ($insideChanged + $outsideChanged) / ($width * $height) } else { 0.0 })
        hasBox          = ($maxX -ge 0)
        boxX            = $minX
        boxY            = $minY
        boxW            = $(if ($maxX -ge 0) { $maxX - $minX + 1 } else { 0 })
        boxH            = $(if ($maxY -ge 0) { $maxY - $minY + 1 } else { 0 })
        threshold       = $Threshold
    }
}

# One PNG out of an exported file, at one instant, through the file's own
# decoder: `-ss` after `-i` so the frame is the one that instant falls on
# rather than the keyframe before it.
function Get-FramePng {
    param([string] $File, [double] $At, [string] $Png)
    if (Test-Path -LiteralPath $Png) { Remove-Item -LiteralPath $Png -Force }
    $made = Invoke-Process -Exe $script:Ffmpeg -TimeoutSec 300 -Arguments @(
        '-y', '-hide_banner', '-loglevel', 'error', '-i', $File,
        '-ss', (Format-Seconds $At), '-frames:v', '1', $Png
    )
    if ($made.Exit -ne 0 -or -not (Test-Path -LiteralPath $Png)) {
        return [pscustomobject]@{ Ok = $false; Why = ("ffmpeg could not pull {0} s out of {1} (exit {2}): {3}" -f (Format-Seconds $At), $File, $made.Exit, (($made.Err, $made.Out) -join ' ').Trim()); Path = $Png }
    }
    return [pscustomobject]@{ Ok = $true; Why = ''; Path = $Png }
}

# ----- usage and defaults ---------------------------------------------------

if ($Help) {
    Show-Usage
    exit 0
}

$script:RunStarted = Get-Date

$repo = Split-Path -Parent $PSScriptRoot
if (-not $ConcatCli) { $ConcatCli = Join-Path $repo 'src\target\quick\concat-cli.exe' }
if (-not $SourceWav) { $SourceWav = Join-Path $repo 'experiments\model-ab\fixtures\sample.wav' }
if (-not $Title) { $Title = $script:DefaultTitle }
if (-not $Ffmpeg) { $Ffmpeg = Join-Path $script:FfmpegBin 'ffmpeg.exe' }
if (-not $Ffprobe) { $Ffprobe = Join-Path $script:FfmpegBin 'ffprobe.exe' }
if (-not $Out) { $Out = Join-Path 'D:\concat-deps' ('export-run-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
if (-not $Json) { $Json = Join-Path $Out 'steps.json' }
$script:Ffmpeg = $Ffmpeg
$script:Ffprobe = $Ffprobe

if ($Width % 2 -ne 0 -or $Height % 2 -ne 0) {
    Write-Host ("[ERROR] {0}x{1}: libopenh264, the only H.264 encoder in this LGPL FFmpeg build, requires even dimensions" -f $Width, $Height)
    exit 1
}

Write-Host 'windows-edited-export: a Chinese title, an effect and a trim, exported and measured'
Write-Host ("  concat-cli : {0}" -f $ConcatCli)
Write-Host ("  source     : {0}" -f $SourceWav)
Write-Host ("  frame      : {0}x{1} @ {2} fps, {3} s, trimmed by {4} s" -f $Width, $Height, $Rate, $SourceSeconds, (Format-Number $TrimSeconds))
Write-Host ("  title      : {0}" -f $Title)
Write-Host ("  out        : {0}" -f $Out)
Write-Host ''

# =========================================================================
# preflight
# =========================================================================
$missing = New-Object System.Collections.Generic.List[string]
if (-not (Test-Path -LiteralPath $ConcatCli)) {
    $missing.Add(("{0} is not there - build it: . D:\concat-deps\build-env.ps1; cd <repo>\src; `$env:CARGO_BUILD_JOBS=2; cargo build --profile quick -p concat-cli" -f $ConcatCli))
}
if (-not (Test-Path -LiteralPath $Ffmpeg) -or -not (Test-Path -LiteralPath $Ffprobe)) {
    $missing.Add(("ffmpeg and ffprobe are needed from {0}" -f $script:FfmpegBin))
}
if (-not (Test-Path -LiteralPath $SourceWav)) {
    $missing.Add(("-SourceWav {0} is not there (the repository's Chinese read-aloud fixture)" -f $SourceWav))
}
if ($missing.Count -gt 0) {
    foreach ($what in $missing) { Write-Host "[ERROR] $what" }
    exit 1
}

# The FFmpeg DLLs are not beside a development build's exe: without this folder
# on PATH the program never reaches main (STATUS_DLL_NOT_FOUND, 0xC0000135).
$onPath = @($env:PATH -split ';' | Where-Object { $_.Trim().TrimEnd('\') -ieq $script:FfmpegBin })
if ($onPath.Count -eq 0) {
    Write-Host ("[ERROR] {0} is not on PATH. A development build finds its FFmpeg DLLs there and nowhere else, and without it every exe here dies at launch with exit code -1073741515 = 0xC0000135 STATUS_DLL_NOT_FOUND, before main and before a log line. Repair it with:`n  . D:\concat-deps\build-env.ps1`n  `$env:PATH = (@(`"`$env:FFMPEG_DIR\bin`") + (`$env:PATH -split ';' | Where-Object {{ `$_ }}) -join ';')" -f $script:FfmpegBin)
    exit 1
}

# The evidence's root, checked before anything is measured: .NET's SHA256 has to
# answer a known question. sha256 of the three bytes `abc` is
# ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad. A machine
# where that fails has no evidence to offer, and says so here rather than at the
# first step that needs a number. -BreakEvidenceTool is the way to exercise the
# *step-level* path instead, so the check stands aside for it.
if (-not $script:BreakEvidenceTool) {
    $probeFile = Join-Path $env:TEMP ('concat-sha-probe-' + [guid]::NewGuid().ToString('N') + '.bin')
    try {
        [System.IO.File]::WriteAllBytes($probeFile, [byte[]]@(0x61, 0x62, 0x63))
        $probe = Get-Sha256 -Path $probeFile
        if ($probe -ne 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') {
            Write-Host ("[ERROR] sha256('abc') came back '{0}', and it is ba7816bf...20015ad: the tool this run measures with is not itself trustworthy, so nothing it says would be" -f $probe)
            exit 1
        }
        Write-Note ("evidence: sha256('abc') = {0}, as it must be" -f $probe)
    } catch {
        Write-Host ("[ERROR] a file's sha256 cannot be taken on this machine: {0}`n  This is .NET's System.Security.Cryptography.SHA256, not Get-FileHash, so a module that failed to load is not the cause. Measure from a shell where PowerShell's own types load, or hash by hand with: certutil -hashfile <file> SHA256" -f $_.Exception.Message)
        exit 1
    } finally {
        if (Test-Path -LiteralPath $probeFile) { Remove-Item -LiteralPath $probeFile -Force -ErrorAction SilentlyContinue }
    }
} else {
    Write-Note 'evidence: -BreakEvidenceTool is on: the preflight self-check stands aside, and the hash of the first file the run needs (material) is left to fail on purpose'
}

$haveDrawing = $null -ne ('System.Drawing.Bitmap' -as [type])
if (-not $haveDrawing) {
    try {
        Add-Type -AssemblyName System.Drawing -ErrorAction Stop
        $haveDrawing = $null -ne ('System.Drawing.Bitmap' -as [type])
    } catch {
        $haveDrawing = $false
    }
}

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$projectRoot = Join-Path $Out 'project'
New-Item -ItemType Directory -Force -Path $projectRoot | Out-Null
$project = Join-Path $projectRoot 'edited-export'

$script:Meta = [ordered]@{
    started      = $script:RunStarted.ToString('o')
    concluded    = ''
    out          = $Out
    concat_cli   = $ConcatCli
    source_wav   = $SourceWav
    source_seconds = $SourceSeconds
    trim_seconds = $TrimSeconds
    width        = $Width
    height       = $Height
    rate         = $Rate
    title        = $Title
    crf          = $Crf
    preset       = $Preset
    timeout_sec  = $TimeoutSec
    ffmpeg       = $script:Ffmpeg
    ffprobe      = $script:Ffprobe
    repo         = $repo
}

# =========================================================================
# step 1: material
# =========================================================================
$stepStarted = Get-Date
$problems = New-Object System.Collections.Generic.List[string]
$carrier = Join-Path $Out 'carrier-20s.mp4'

$source = Get-MediaSummary -File $SourceWav
# The evidence starts here, and it may not throw its way out of the step: a
# hash that cannot be taken is a FAIL with the reason on it, never a step that
# vanishes. (It did once: the missing hash was dotted into the detail and took
# the whole [STEP] line with it.)
$sourceSha = $null
try {
    $sourceSha = Get-Sha256 -Path $SourceWav
} catch {
    $problems.Add(("the sha256 of {0} could not be taken: {1}" -f $SourceWav, $_.Exception.Message))
}
Write-Note ("material: {0} is {1} B, {2} s, {3} Hz x {4}, sha256 {5}" -f (Split-Path -Leaf $SourceWav), $source.size, (Format-Seconds $source.seconds), $source.rate, $source.channels, (Format-Hash $sourceSha -Length 0))
if (-not $source.ok) { $problems.Add(("-SourceWav {0} could not be probed" -f $SourceWav)) }
else {
    if ([Math]::Abs($source.seconds - $SourceSeconds) -gt 0.05) {
        $problems.Add(("the read-aloud is {0} s and the carrier is asked for {1} s" -f (Format-Seconds $source.seconds), $SourceSeconds))
    }
    if ($null -ne $sourceSha -and $sourceSha -ne $script:ShortSha256) {
        Write-Note ("material: the read-aloud's sha256 is not the 20 s fixture experiments/e2e/run.ps1 measured ({0}); this run's material is not that file" -f (Format-Hash $script:ShortSha256))
    }
}

if (Test-Path -LiteralPath $carrier) { Remove-Item -LiteralPath $carrier -Force }
$made = Invoke-Process -Exe $script:Ffmpeg -TimeoutSec 900 -Arguments @(
    '-y', '-hide_banner', '-loglevel', 'error',
    '-f', 'lavfi', '-i', ("testsrc2=size={0}x{1}:rate={2}:duration={3}" -f $Width, $Height, $Rate, $SourceSeconds),
    '-i', $SourceWav, '-map', '0:v', '-map', '1:a',
    '-c:v', 'libopenh264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '96k', '-shortest',
    $carrier
)
$material = Get-MediaSummary -File $carrier
if ($made.Exit -ne 0 -or -not $material.ok -or $material.video -eq '') {
    $problems.Add(("the `{0}x{1}` carrier could not be made (exit {2}): {3}" -f $Width, $Height, $made.Exit, (($made.Err, $made.Out) -join ' ').Trim()))
} else {
    if ([Math]::Abs($material.seconds - $SourceSeconds) -gt 0.05) {
        $problems.Add(("the carrier is {0} s, not {1} s" -f (Format-Seconds $material.seconds), $SourceSeconds))
    }
    if ($material.codec -ne 'h264') { $problems.Add(("the carrier's picture is {0}, not h264" -f $material.codec)) }
    if ($material.width -ne $Width -or $material.height -ne $Height) {
        $problems.Add(("the carrier is {0}x{1}, not {2}x{3}" -f $material.width, $material.height, $Width, $Height))
    }
    if ($material.audio -eq '') { $problems.Add('the carrier has no sound stream') }
}
Write-Note ("material: {0} is {1} B, {2} s, {3}, sound {4}" -f (Split-Path -Leaf $carrier), $material.size, (Format-Seconds $material.seconds), $material.video, $material.audio)

$stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
$carrierSha = $null
try {
    $carrierSha = Get-Sha256 -Path $carrier
} catch {
    $problems.Add(("the sha256 of {0} could not be taken: {1}" -f $carrier, $_.Exception.Message))
}
$materialNumbers = [ordered]@{
    source_wav      = $SourceWav
    source_sha256  = $sourceSha
    source_seconds = $source.seconds
    source_rate    = $source.rate
    source_channels = $source.channels
    carrier        = $carrier
    carrier_bytes  = $material.size
    carrier_seconds = $material.seconds
    carrier_video  = $material.video
    carrier_audio  = $material.audio
    carrier_sha256 = $carrierSha
}
if ($problems.Count -eq 0) {
    Add-Step -Name 'material' -Status 'PASS' -Detail ("{0} s {1}x{2} {3} + aac from {4} (sha256 {5}), {6} B" -f (Format-Seconds $material.seconds), $material.width, $material.height, $material.codec, (Split-Path -Leaf $SourceWav), (Format-Hash $sourceSha), $material.size) -Seconds $stepSeconds -Numbers $materialNumbers
} else {
    Add-Step -Name 'material' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $materialNumbers
    Write-Host '[NOTE] no material, so nothing after this can run'
}

$materialOk = (Get-StepStatus 'material') -eq 'PASS'

# =========================================================================
# steps 2..7: one API session
# =========================================================================
$session = $null
$exportFull = Join-Path $Out 'edited-full.mp4'
$exportFullAgain = Join-Path $Out 'edited-full-again.mp4'
$exportTitled = Join-Path $Out 'edited-titled-only.mp4'
$exportPlain = Join-Path $Out 'edited-plain.mp4'
$videoClip = ''
$titleClip = ''
$chosenEffect = $null
$timelineSeconds = 0.0
$titleRect = $null
$full = $null

try {
    $session = Start-ApiSession -Exe $ConcatCli -WorkingDirectory $Out

    $version = Invoke-Api -Session $session -Method 'version' -TimeoutMs 60000
    if (-not (Test-ApiError $version)) {
        $capabilities = (@($version.result.capabilities) -join ', ')
        Write-Note ("api: concat {0}, api {1}; capabilities: {2}" -f $version.result.concat, $version.result.apiVersion, $capabilities)
        $script:Meta['api'] = [ordered]@{ concat = "$($version.result.concat)"; api = "$($version.result.apiVersion)"; capabilities = $capabilities }
    } else {
        Write-Note ('api: version: ' + (Format-ErrorReply $version))
    }

    # ----- step 2: the project and its clip -----
    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    if (-not $materialOk) {
        Add-Step -Name 'project' -Status 'SKIP' -Detail 'depends on material, which did not pass'
    } else {
        if (Test-Path -LiteralPath $project) { Remove-Item -LiteralPath $project -Recurse -Force -ErrorAction SilentlyContinue }
        $created = Invoke-Api -Session $session -Method 'project.create' -Params ([ordered]@{
                location = $projectRoot
                name     = 'edited-export'
                video    = [ordered]@{ width = $Width; height = $Height; rateNum = $Rate; rateDen = 1 }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $created) { $problems.Add('project.create: ' + (Format-ErrorReply $created)) }
        $opened = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $project }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $opened) { $problems.Add('project.open: ' + (Format-ErrorReply $opened)) }
        else {
            $settings = $opened.result.settings
            Write-Note ("project: {0} is {1}x{2} at {3}/{4}" -f $settings.name, $settings.width, $settings.height, $settings.rateNum, $settings.rateDen)
            if ([int]$settings.width -ne $Width -or [int]$settings.height -ne $Height) {
                $problems.Add(("the project came back {0}x{1}, not {2}x{3}" -f $settings.width, $settings.height, $Width, $Height))
            }
        }

        $imported = Invoke-Api -Session $session -Method 'media.import' -Params ([ordered]@{ path = $project; file = $carrier }) -TimeoutMs ($TimeoutSec * 1000)
        $mediaId = ''
        if (-not (Test-ApiError $imported) -and $null -ne $imported.result -and $null -ne $imported.result.PSObject.Properties['createdId']) {
            $mediaId = "$($imported.result.createdId)"
        }
        if (-not $mediaId) { $problems.Add('media.import: ' + (Format-ErrorReply $imported)) }

        if ($mediaId) {
            $placed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                    path    = $project
                    command = [ordered]@{ op = 'addClipAtFirstFree'; mediaId = $mediaId; start = 0 }
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $placed -or $null -eq $placed.result.PSObject.Properties['createdId']) {
                $problems.Add('addClipAtFirstFree: ' + (Format-ErrorReply $placed))
            } else {
                $videoClip = "$($placed.result.createdId)"
                $timelineSeconds = Get-TimelineSeconds $placed.result.project
                Write-Note ("project: clip {0} on the timeline, {1} s" -f $videoClip, (Format-Seconds $timelineSeconds))
            }
        }

        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $projectNumbers = [ordered]@{
            project        = $project
            video_clip     = $videoClip
            timeline_seconds = $timelineSeconds
        }
        if ($problems.Count -eq 0) {
            Add-Step -Name 'project' -Status 'PASS' -Detail ("{0}x{1} @ {2} fps, clip {3} at 0 s, timeline {4} s" -f $Width, $Height, $Rate, (Format-Id $videoClip), (Format-Seconds $timelineSeconds)) -Seconds $stepSeconds -Numbers $projectNumbers
        } else {
            Add-Step -Name 'project' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $projectNumbers
        }
    }

    # ----- step 3: the three edits -----
    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    if ((Get-StepStatus 'project') -ne 'PASS') {
        Add-Step -Name 'edit' -Status 'SKIP' -Detail ("depends on project (which was {0})" -f (Get-StepStatus 'project'))
    } else {
        # 3a. the one trim: the clip's tail, exactly -TrimSeconds. `delta` is a
        # signed number of seconds where right is positive, so taking seconds
        # off the tail is a negative delta.
        $trimmed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                path    = $project
                command = [ordered]@{ op = 'trimClip'; clipId = $videoClip; edge = 'end'; delta = (-1.0 * $TrimSeconds); ripple = $false }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $trimmed) {
            $problems.Add('trimClip (end, -' + (Format-Number $TrimSeconds) + ' s): ' + (Format-ErrorReply $trimmed))
        } else {
            $timelineSeconds = Get-TimelineSeconds $trimmed.result.project
            $expected = $SourceSeconds - $TrimSeconds
            Write-Note ("edit: trimClip took {0} s off the tail; the timeline is {1} s and {2} - {0} = {3} s" -f (Format-Number $TrimSeconds), (Format-Seconds $timelineSeconds), $SourceSeconds, (Format-Number $expected))
            if ([Math]::Abs($timelineSeconds - $expected) -gt (1.0 / $Rate)) {
                $problems.Add(("the timeline is {0} s after the trim, not the {1} s the trim asks for (one frame is {2} s)" -f (Format-Seconds $timelineSeconds), (Format-Number $expected), (Format-Number (1.0 / $Rate) '0.000000')))
            }
        }

        # 3b. the title. `above: true` puts it on the first free lane over the
        # picture rather than the lowest free one; no offsetY, so it is
        # centred, which is what makes clips.bounds' predicted rectangle a
        # number this script can compute rather than assume.
        $titleStyle = [ordered]@{
            content   = $Title
            font_size = 0.16
            color     = '#ffffff'
            stroke_color = '#000000'
            stroke_width = 0.02
            shadow    = $true
        }
        $added = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                path    = $project
                command = [ordered]@{
                    op       = 'addTextClip'
                    start    = 0
                    duration = $timelineSeconds
                    above    = $true
                    style    = $titleStyle
                }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $added -or $null -eq $added.result.PSObject.Properties['createdId']) {
            $problems.Add('addTextClip: ' + (Format-ErrorReply $added))
        } else {
            $titleClip = "$($added.result.createdId)"
            $written = $added.result.project.items.PSObject.Properties[$titleClip]
            $content = ''
            if ($null -ne $written) { $content = Get-TitleContent -Item $written.Value -Expected $Title }
            Write-Note ("edit: title clip {0} carries '{1}' ({2} characters) from 0 to {3} s" -f (Format-Id $titleClip), $content, $content.Length, (Format-Seconds (Get-ClipItem -Project $added.result.project -ClipId $titleClip).len))
            if ($content -ne $Title) {
                $problems.Add(("the title clip holds '{0}', not the '{1}' that was asked for" -f $content, $Title))
            }
        }

        # 3c. a real effect package, its id taken from the catalogue.
        $catalogue = Invoke-Api -Session $session -Method 'catalogue.list' -Params ([ordered]@{ kind = 'effect' }) -TimeoutMs ($TimeoutSec * 1000)
        $packages = @()
        if (Test-ApiError $catalogue) {
            $problems.Add('catalogue.list: ' + (Format-ErrorReply $catalogue))
        } else {
            $packages = @($catalogue.result)
            Write-Note ("edit: the catalogue names {0} packages of kind effect: {1}" -f $packages.Count, (($packages | ForEach-Object { $_.id }) -join ', '))
        }

        $pick = $null
        if ($packages.Count -gt 0) {
            if ($EffectId) {
                $pick = @($packages | Where-Object { "$($_.id)" -eq $EffectId }) | Select-Object -First 1
                if ($null -eq $pick) { $problems.Add(("-EffectId {0} is not in catalogue.list's effects" -f $EffectId)) }
            } else {
                # A whole-frame change is wanted, so the packages whose names
                # say they repaint the picture come first, and the very first
                # one is the fallback: whatever the catalogue lists is real,
                # and the pixel comparison later says whether it changed
                # anything.
                foreach ($hint in @('vignette', 'blur', 'glow', 'grain', 'pixelate', 'sharpen', 'chromatic', 'vhs', 'posterize', 'noise')) {
                    if ($null -ne $pick) { break }
                    $pick = @($packages | Where-Object { ("$($_.id) $($_.name)").ToLowerInvariant().Contains($hint) }) | Select-Object -First 1
                }
                if ($null -eq $pick) { $pick = @($packages)[0] }
            }
        }

        $effectChain = @()
        if ($null -ne $pick) {
            # One numeric knob pushed to its end stop, so a package whose
            # defaults are invisible cannot make this measurement vacuous.
            $knob = $null
            $numeric = @($pick.params | Where-Object { @('float', 'int') -contains "$($_.type)" })
            if ($pick.intensity) {
                $knob = @($numeric | Where-Object { "$($_.key)" -eq "$($pick.intensity)" }) | Select-Object -First 1
            }
            if ($null -eq $knob) { $knob = @($numeric) | Select-Object -First 1 }
            $params = [ordered]@{}
            $knobNote = 'its defaults'
            if ($null -ne $knob) {
                $value = [double]$knob.max
                if ($value -eq [double]$knob.default) { $value = [double]$knob.min }
                $params[$knob.key] = $value
                $knobNote = ("{0}={1} (its {2} end stop, default {3})" -f $knob.key, (Format-Number $value '0.###'), 'max', (Format-Number ([double]$knob.default) '0.###'))
            }
            $chosenEffect = [ordered]@{ id = "$($pick.id)"; name = "$($pick.name)"; category = "$($pick.category)"; knobs = $knobNote; params = $params }
            $effectChain = @([ordered]@{ id = "$($pick.id)"; params = $params; enabled = $true })
            Write-Note ("edit: effect {0} ('{1}', {2}) with {3}" -f $pick.id, $pick.name, $pick.category, $knobNote)
        }

        if ($effectChain.Count -gt 0) {
            $applied = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                    path    = $project
                    command = [ordered]@{ op = 'updateClip'; clipId = $videoClip; patch = [ordered]@{ videoEffects = $effectChain } }
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $applied) {
                $problems.Add('updateClip (videoEffects): ' + (Format-ErrorReply $applied))
            } else {
                # The document is the other half of the proof: the chain the
                # renderer will read is on the clip, with the id chosen here.
                $clip = $applied.result.project.items.PSObject.Properties[$videoClip]
                $ids = @()
                if ($null -ne $clip) { $ids = Get-EffectIds -Item $clip.Value }
                Write-Note ("edit: the picture clip carries {0} video effect(s): {1}" -f $ids.Count, ($ids -join ', '))
                if ($ids -notcontains "$($chosenEffect.id)") {
                    $problems.Add(("the clip's videoEffects hold {0}, not {1}" -f ($ids -join ','), $chosenEffect.id))
                }
            }
        }

        $document = $null
        $view = Invoke-Api -Session $session -Method 'project.get' -Params ([ordered]@{ path = $project }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $view) { $problems.Add('project.get after the edits: ' + (Format-ErrorReply $view)) }
        else {
            $document = $view.result.project
            $timelineSeconds = Get-TimelineSeconds $document
            $items = 0
            foreach ($item in $document.items.PSObject.Properties) { $items++ }
            Write-Note ("edit: the timeline holds {0} clip(s) and runs {1} s" -f $items, (Format-Seconds $timelineSeconds))
            if ([Math]::Abs($timelineSeconds - ($SourceSeconds - $TrimSeconds)) -gt (1.0 / $Rate)) {
                $problems.Add(("the timeline is {0} s with the title on it, and the trimmed clip is {1} s" -f (Format-Seconds $timelineSeconds), (Format-Number ($SourceSeconds - $TrimSeconds))))
            }
        }

        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $editNumbers = [ordered]@{
            trim_seconds     = $TrimSeconds
            timeline_seconds = $timelineSeconds
            title_clip       = $titleClip
            title            = $Title
            effect           = $chosenEffect
            catalogue_effects = $packages.Count
        }
        if ($problems.Count -eq 0) {
            Add-Step -Name 'edit' -Status 'PASS' -Detail ("trimClip -{0} s -> {1} s; title '{2}' from 0 s; effect {3} ({4})" -f (Format-Number $TrimSeconds), (Format-Seconds $timelineSeconds), $Title, $chosenEffect.id, $chosenEffect.knobs) -Seconds $stepSeconds -Numbers $editNumbers
        } else {
            Add-Step -Name 'edit' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $editNumbers
        }
    }

    # ----- step 4: where the title's ink is painted -----
    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    if ((Get-StepStatus 'edit') -ne 'PASS') {
        Add-Step -Name 'bounds' -Status 'SKIP' -Detail ("depends on edit (which was {0})" -f (Get-StepStatus 'edit'))
    } else {
        $bounds = Invoke-Api -Session $session -Method 'clips.bounds' -Params ([ordered]@{ path = $project }) -TimeoutMs ($TimeoutSec * 1000)
        $entry = $null
        if (Test-ApiError $bounds) {
            $problems.Add('clips.bounds: ' + (Format-ErrorReply $bounds))
        } else {
            $entries = @($bounds.result)
            $entry = @($entries | Where-Object { "$($_.clipId)" -eq $titleClip }) | Select-Object -First 1
            Write-Note ("bounds: clips.bounds answered for {0} clip(s); the title clip is {1}" -f $entries.Count, $(if ($null -ne $entry) { 'one of them' } else { 'not among them' }))
            if ($null -eq $entry) { $problems.Add(("clips.bounds answered for {0} clips and not for the title clip {1}" -f $entries.Count, $titleClip)) }
        }
        if ($null -ne $entry) {
            # The block is in fractions of the frame, before the clip's own
            # scale, stretch and turn; the title has none of the three, so the
            # centre is the frame's centre moved by the offsets, exactly as
            # concat-render's Geometry::of computes it.
            $blockW = [Math]::Round([double]$entry.width * $Width)
            $blockH = [Math]::Round([double]$entry.height * $Height)
            $centreX = $Width / 2.0 + [double]$entry.offsetX * $Width
            $centreY = $Height / 2.0 + [double]$entry.offsetY * $Height
            $rectX = [Math]::Max(0, [int][Math]::Round($centreX - $blockW / 2.0))
            $rectY = [Math]::Max(0, [int][Math]::Round($centreY - $blockH / 2.0))
            $rectW = [Math]::Min($Width - $rectX, [int]$blockW)
            $rectH = [Math]::Min($Height - $rectY, [int]$blockH)
            $titleRect = @{ x = $rectX; y = $rectY; w = $rectW; h = $rectH }
            Write-Note ("bounds: the title's block is {0} x {1} of the frame (width {2}, height {3}), centre at ({4}, {5}), so its rectangle is {6},{7} {8}x{9} px" -f
                (Format-Number ([double]$entry.width) '0.0000'), (Format-Number ([double]$entry.height) '0.0000'),
                (Format-Number ([double]$entry.offsetX) '0.0000'), (Format-Number ([double]$entry.offsetY) '0.0000'),
                (Format-Number $centreX '0.0'), (Format-Number $centreY '0.0'), $rectX, $rectY, $rectW, $rectH)
            if ($rectW -le 0 -or $rectH -le 0) { $problems.Add('the title block came back with no area') }
        }
        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $boundsNumbers = [ordered]@{
            entry     = $entry
            rect      = $titleRect
            frame     = "$($Width)x$($Height)"
        }
        if ($problems.Count -eq 0) {
            Add-Step -Name 'bounds' -Status 'PASS' -Detail ("the title's block is {0}x{1} px at {2},{3}" -f $titleRect.w, $titleRect.h, $titleRect.x, $titleRect.y) -Seconds $stepSeconds -Numbers $boundsNumbers
        } else {
            Add-Step -Name 'bounds' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $boundsNumbers
        }
    }

    # ----- step 5: three exports of one timeline -----
    # `Export-One` runs `export.run`, waits for the job's ending event and
    # answers with the file it wrote, or the reason there is none.
    function Export-One {
        param([string] $Path, [string] $Why)
        $result = [pscustomobject]@{
            Ok      = $false
            Why     = ''
            Path    = $Path
            Bytes   = 0
            Sha256  = ''
            Seconds = 0.0
            Frames  = 0
            Wall    = 0.0
            Probe   = $null
        }
        if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Force }
        $started = Get-Date
        $run = Invoke-Api -Session $session -Method 'export.run' -Params ([ordered]@{
                path   = $project
                output = $Path
                crf    = $Crf
                preset = $Preset
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $run) {
            $result.Why = ('export.run (' + $Why + '): ' + (Format-ErrorReply $run))
            return $result
        }
        $job = "$($run.result.job)"
        $waited = Wait-Job -Session $session -Job $job
        $result.Wall = ((Get-Date) - $started).TotalSeconds
        $result.Frames = $waited.Frames
        if ($waited.Kind -eq 'timeout') {
            $detail = ("export job {0} ({1}) did not end within {2} s" -f $job, $Why, $TimeoutSec)
            if ($null -ne $waited.Last) {
                $detail += (" (last export.progress: frame {0}/{1}, stage {2})" -f $waited.Last.frame, $waited.Last.total, $waited.Last.stage)
            }
            $result.Why = $detail
            return $result
        }
        if ($waited.Kind -eq 'failed') {
            $result.Why = ('export.failed (' + $Why + '): ' + (Format-ErrorReply ([pscustomobject]@{ error = $waited.Event.params.error })))
            return $result
        }
        if (-not [System.IO.File]::Exists($Path)) {
            $result.Why = ("export.done ({0}) named no file: {1} is not there" -f $Why, $Path)
            return $result
        }
        $result.Ok = $true
        $result.Bytes = Get-Bytes -Path $Path
        # The same rule as everywhere else: a hash that cannot be taken is this
        # export's failure, said, not an exception out of the step.
        try {
            $result.Sha256 = Get-Sha256 -Path $Path
        } catch {
            $result.Ok = $false
            $result.Why = ("the sha256 of {0} ({1}) could not be taken: {2}" -f $Path, $Why, $_.Exception.Message)
            return $result
        }
        $result.Probe = Get-MediaSummary -File $Path
        $result.Seconds = $result.Probe.seconds
        return $result
    }

    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    $titled = $null
    $plain = $null
    if ((Get-StepStatus 'edit') -ne 'PASS') {
        Add-Step -Name 'export' -Status 'SKIP' -Detail ("depends on edit (which was {0})" -f (Get-StepStatus 'edit'))
    } else {
        $full = Export-One -Path $exportFull -Why 'title and effect'
        if (-not $full.Ok) { $problems.Add($full.Why) }
        else {
            Write-Note ("export: full {0} in {1} s of wall clock, {2} B, sha256 {3}" -f (Split-Path -Leaf $full.Path), (Format-Seconds $full.Wall), $full.Bytes, (Format-Hash $full.Sha256 -Length 0))
        }

        # The same project, the same settings, a second time: criterion 3.
        $again = Export-One -Path $exportFullAgain -Why 'title and effect, second time'
        if (-not $again.Ok) { $problems.Add($again.Why) }
        else {
            Write-Note ("export: the same export again {0} B, sha256 {1}" -f $again.Bytes, (Format-Hash $again.Sha256 -Length 0))
            $same = ($again.Sha256 -eq $full.Sha256)
            Write-Note ("export: the two files are {0}" -f $(if ($same) { 'byte for byte identical' } else { 'NOT byte for byte identical' }))
            $script:Determinism = [ordered]@{
                same      = $same
                first     = $full.Sha256
                second    = $again.Sha256
                first_bytes = $full.Bytes
                second_bytes = $again.Bytes
            }
            if (-not $same) {
                # Named, not guessed: the first byte they differ at, and the
                # format tags ffprobe reads out of each, which is where a
                # creation time would be.
                $script:Determinism['why'] = (Get-Difference -Left $exportFull -Right $exportFullAgain)
            }
        }

        # The title alone, then nothing: the control the criterion asks for.
        $off = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                path    = $project
                command = [ordered]@{ op = 'updateClip'; clipId = $videoClip; patch = [ordered]@{ videoEffects = @() } }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $off) { $problems.Add('updateClip (clear videoEffects): ' + (Format-ErrorReply $off)) }
        else {
            $leftIds = Get-EffectIds -Item $off.result.project.items.PSObject.Properties[$videoClip].Value
            Write-Note ("export: the effect is off the clip ({0} chain entries left)" -f $leftIds.Count)
            $titled = Export-One -Path $exportTitled -Why 'title only'
            if (-not $titled.Ok) { $problems.Add($titled.Why) }
            else { Write-Note ("export: title only {0} B, sha256 {1}" -f $titled.Bytes, (Format-Hash $titled.Sha256 -Length 0)) }
        }

        if ($titleClip) {
            $removed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                    path    = $project
                    command = [ordered]@{ op = 'removeClips'; clipIds = @($titleClip); ripple = $false }
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $removed) { $problems.Add('removeClips (the title): ' + (Format-ErrorReply $removed)) }
            else {
                $left = Get-TimelineSeconds $removed.result.project
                Write-Note ("export: the title is off; the timeline is {0} s" -f (Format-Seconds $left))
                if ([Math]::Abs($left - ($SourceSeconds - $TrimSeconds)) -gt (1.0 / $Rate)) {
                    $problems.Add(("taking the title off left the timeline at {0} s, not {1} s" -f (Format-Seconds $left), (Format-Number ($SourceSeconds - $TrimSeconds))))
                }
                $plain = Export-One -Path $exportPlain -Why 'neither title nor effect'
                if (-not $plain.Ok) { $problems.Add($plain.Why) }
                else { Write-Note ("export: the plain control {0} B, sha256 {1}" -f $plain.Bytes, (Format-Hash $plain.Sha256 -Length 0)) }
            }
        }

        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $exportNumbers = [ordered]@{
            full         = $full
            full_again   = $again
            titled       = $titled
            plain        = $plain
            determinism  = $script:Determinism
            crf          = $Crf
            preset       = $Preset
        }
        if ($problems.Count -eq 0) {
            $same = $script:Determinism.same
            Add-Step -Name 'export' -Status 'PASS' -Detail ("full {0} B sha256 {1}, twice {2}; title only {3} B; plain {4} B" -f $full.Bytes, (Format-Hash $full.Sha256), $(if ($same) { 'byte-identical' } else { 'DIFFERENT' }), $titled.Bytes, $plain.Bytes) -Seconds $stepSeconds -Numbers $exportNumbers
        } else {
            Add-Step -Name 'export' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $exportNumbers
        }
    }

    # ----- step 6: what ffprobe says about the full export -----
    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    if ($null -eq $full -or -not $full.Ok) {
        Add-Step -Name 'verify' -Status 'SKIP' -Detail 'no export to measure'
    } else {
        $probe = $full.Probe
        $frame = 1.0 / $Rate
        $expected = $SourceSeconds - $TrimSeconds
        $rawVideo = Invoke-Ffprobe -Entries 'stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,nb_frames,duration' -Format 'default=noprint_wrappers=1' -Extra @('-select_streams', 'v:0') -File $exportFull
        foreach ($line in (Get-Lines $rawVideo.Out)) { Write-Note ("verify: ffprobe {0}" -f $line) }
        $rawFormat = Invoke-Ffprobe -Entries 'format=format_name,duration,size,bit_rate' -Format 'default=noprint_wrappers=1' -Extra @() -File $exportFull
        foreach ($line in (Get-Lines $rawFormat.Out)) { Write-Note ("verify: ffprobe {0}" -f $line) }
        $rawAudio = Invoke-Ffprobe -Entries 'stream=codec_name,sample_rate,channels' -Format 'csv=p=0' -Extra @('-select_streams', 'a:0') -File $exportFull
        Write-Note ("verify: ffprobe sound: {0}" -f (@(Get-Lines $rawAudio.Out) -join ' '))

        Write-Note ("verify: {0} bytes, sha256 {1}" -f $full.Bytes, (Format-Hash $full.Sha256 -Length 0))
        if ($full.Bytes -le 102400) { $problems.Add(("the file is {0} B, not over 102400 B" -f $full.Bytes)) }
        if ([Math]::Abs($probe.seconds - $expected) -gt $frame) {
            $problems.Add(("ffprobe says {0} s, and the timeline is {1} s +/- 1 frame ({2} s)" -f (Format-Seconds $probe.seconds), (Format-Number $expected), (Format-Number $frame '0.000000')))
        }
        if ($probe.codec -ne 'h264') { $problems.Add(("the codec is {0}, not h264" -f $probe.codec)) }
        if ($probe.pix_fmt -ne 'yuv420p') { $problems.Add(("the pixel format is {0}, not yuv420p" -f $probe.pix_fmt)) }
        if ($probe.width -ne $Width -or $probe.height -ne $Height) {
            $problems.Add(("the picture is {0}x{1}, and the project is {2}x{3}" -f $probe.width, $probe.height, $Width, $Height))
        }
        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $verifyNumbers = [ordered]@{
            path        = $exportFull
            bytes       = $full.Bytes
            sha256      = $full.Sha256
            seconds     = $probe.seconds
            width       = $probe.width
            height      = $probe.height
            codec       = $probe.codec
            pix_fmt     = $probe.pix_fmt
            frames      = $probe.frames
            expected_seconds = $expected
            frame_seconds = $frame
            probe_video = $probe.video
            probe_audio = $probe.audio
        }
        if ($problems.Count -eq 0) {
            $megabytes = (Format-Number ($full.Bytes / 1MB) '0.00') + ' MB'
            $shortSha = Format-Hash $full.Sha256
            $detail = "{0} B ({1}); sha256 {2}; {3} s +/- 1 frame of {4} s; {5}x{6} {7} {8}" -f $full.Bytes, $megabytes, $shortSha, (Format-Seconds $probe.seconds), (Format-Number $expected), $probe.width, $probe.height, $probe.codec, $probe.pix_fmt
            Add-Step -Name 'verify' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $verifyNumbers
        } else {
            Add-Step -Name 'verify' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $verifyNumbers
        }
    }

    # ----- step 7: the edit, measured on the exported frames -----
    $stepStarted = Get-Date
    $problems = New-Object System.Collections.Generic.List[string]
    if ((Get-StepStatus 'verify') -ne 'PASS' -or (Get-StepStatus 'bounds') -ne 'PASS' -or $null -eq $plain -or -not $plain.Ok -or $null -eq $titled -or -not $titled.Ok) {
        Add-Step -Name 'evidence' -Status 'SKIP' -Detail 'the three exports or the predicted rectangle are not there, so nothing can be compared'
    } elseif (-not $haveDrawing) {
        Add-Step -Name 'evidence' -Status 'SKIP' -Detail 'System.Drawing is not available here, so the frames cannot be compared pixel by pixel'
    } else {
        $moments = @(2.0, 9.0, 16.0)
        $titleRows = New-Object System.Collections.Generic.List[object]
        $effectRows = New-Object System.Collections.Generic.List[object]
        $controlRows = New-Object System.Collections.Generic.List[object]
        $frameProblems = New-Object System.Collections.Generic.List[string]

        foreach ($moment in $moments) {
            $stamp = ([int]($moment * 1000)).ToString('00000')
            $pngFull = Join-Path $Out ("frame-full-{0}ms.png" -f $stamp)
            $pngTitled = Join-Path $Out ("frame-titled-{0}ms.png" -f $stamp)
            $pngPlain = Join-Path $Out ("frame-plain-{0}ms.png" -f $stamp)
            $a = Get-FramePng -File $exportFull -At $moment -Png $pngFull
            $b = Get-FramePng -File $exportTitled -At $moment -Png $pngTitled
            $c = Get-FramePng -File $exportPlain -At $moment -Png $pngPlain
            if (-not $a.Ok -or -not $b.Ok -or -not $c.Ok) {
                $frameProblems.Add((@($a.Why, $b.Why, $c.Why) | Where-Object { $_ }) -join '; ')
                continue
            }
            $fullFrame = Read-Frame -Path $pngFull
            $titledFrame = Read-Frame -Path $pngTitled
            $plainFrame = Read-Frame -Path $pngPlain

            # title: titled vs plain, both without the effect
            $titleDiff = Compare-Frames -Left $titledFrame -Right $plainFrame -Rect $titleRect
            # effect: full vs titled, both with the title
            $effectDiff = Compare-Frames -Left $fullFrame -Right $titledFrame -Rect $titleRect
            # the control the criterion names: full vs plain
            $controlDiff = Compare-Frames -Left $fullFrame -Right $plainFrame -Rect $titleRect

            $titleRows.Add([pscustomobject]@{ at = $moment; inside = $titleDiff.insideMean; outside = $titleDiff.outsideMean; insideShare = $titleDiff.insideShare; outsideShare = $titleDiff.outsideShare; box = ("{0},{1} {2}x{3}" -f $titleDiff.boxX, $titleDiff.boxY, $titleDiff.boxW, $titleDiff.boxH) })
            $effectRows.Add([pscustomobject]@{ at = $moment; inside = $effectDiff.insideMean; outside = $effectDiff.outsideMean; changed = $effectDiff.changedShare })
            $controlRows.Add([pscustomobject]@{ at = $moment; inside = $controlDiff.insideMean; outside = $controlDiff.outsideMean; changed = $controlDiff.changedShare })

            Write-Note ("evidence: at {0} s the title's rectangle {1},{2} {3}x{4} differs by {5} a channel inside it and {6} outside (titled vs plain)" -f
                (Format-Seconds $moment), $titleRect.x, $titleRect.y, $titleRect.w, $titleRect.h,
                (Format-Number $titleDiff.insideMean '0.00'), (Format-Number $titleDiff.outsideMean '0.00'))
            $titleShare = (Format-Number ($titleDiff.insideShare * 100) '0.00') + ' percent of it'
            Write-Note ("evidence: at {0} s {1} changed inside the title's rectangle, and its ink's own box is {2},{3} {4}x{5}" -f
                (Format-Seconds $moment), $titleShare,
                $titleDiff.boxX, $titleDiff.boxY, $titleDiff.boxW, $titleDiff.boxH)
            $noiseShare = (Format-Number ($titleDiff.outsideShare * 100) '0.000') + ' percent of the rest'
            Write-Note ("evidence: at {0} s the title left {1} of the frame (outside its rectangle) changed: two encodes of one picture disagree in a handful of pixels, and that is the codec, not the title" -f
                (Format-Seconds $moment), $noiseShare)
            $effectShare = (Format-Number ($effectDiff.changedShare * 100) '0.00') + ' percent'
            Write-Note ("evidence: at {0} s the effect (full vs titled) differs by {1} a channel over the frame, {2} of its pixels changed" -f
                (Format-Seconds $moment), (Format-Number $effectDiff.outsideMean '0.00'), $effectShare)
            $controlShare = (Format-Number ($controlDiff.changedShare * 100) '0.00') + ' percent'
            Write-Note ("evidence: at {0} s the control (full vs plain) differs by {1} inside the title's rectangle and {2} outside, {3} of the frame changed" -f
                (Format-Seconds $moment), (Format-Number $controlDiff.insideMean '0.00'), (Format-Number $controlDiff.outsideMean '0.00'), $controlShare)

            # The title has to be where clips.bounds said it is. Two independent
            # measurements have to agree: the rectangle clips.bounds predicts
            # from the document, and the box the exported pixels actually
            # changed in. A block of ink is allowed to be a few pixels off its
            # prediction (antialiasing, the rasteriser's own rounding at the
            # edges), and 25% of the block's size is the room a glyph's edges
            # have; anything wider is a title drawn somewhere else.
            $slackX = [Math]::Max(6, [int]($titleRect.w * 0.25))
            $slackY = [Math]::Max(6, [int]($titleRect.h * 0.25))
            if (-not $titleDiff.hasBox) {
                $frameProblems.Add(("at {0} s nothing changed inside the title's rectangle between the titled and the plain export" -f (Format-Seconds $moment)))
            } else {
                if ([Math]::Abs($titleDiff.boxW - $titleRect.w) -gt $slackX) {
                    $frameProblems.Add(("at {0} s the title's ink is {1} px wide, and clips.bounds predicted {2} px (+/- {3})" -f (Format-Seconds $moment), $titleDiff.boxW, $titleRect.w, $slackX))
                }
                if ([Math]::Abs($titleDiff.boxH - $titleRect.h) -gt $slackY) {
                    $frameProblems.Add(("at {0} s the title's ink is {1} px tall, and clips.bounds predicted {2} px (+/- {3})" -f (Format-Seconds $moment), $titleDiff.boxH, $titleRect.h, $slackY))
                }
                $inkCentreX = $titleDiff.boxX + $titleDiff.boxW / 2.0
                $inkCentreY = $titleDiff.boxY + $titleDiff.boxH / 2.0
                $predictedX = $titleRect.x + $titleRect.w / 2.0
                $predictedY = $titleRect.y + $titleRect.h / 2.0
                if ([Math]::Abs($inkCentreX - $predictedX) -gt 6 -or [Math]::Abs($inkCentreY - $predictedY) -gt 6) {
                    $frameProblems.Add(("at {0} s the title's ink sits at ({1}, {2}), and clips.bounds puts its centre at ({3}, {4})" -f
                            (Format-Seconds $moment), (Format-Number $inkCentreX '0.0'), (Format-Number $inkCentreY '0.0'), (Format-Number $predictedX '0.0'), (Format-Number $predictedY '0.0')))
                }
            }
            if ($titleDiff.insideMean -le 8.0) {
                $frameProblems.Add(("at {0} s the title's rectangle differs by {1} a channel between the titled and the plain export: no title was drawn there" -f (Format-Seconds $moment), (Format-Number $titleDiff.insideMean '0.00')))
            }
            if ($titleDiff.outsideMean -ge 4.0 -or $titleDiff.outsideShare -ge 0.005) {
                $frameProblems.Add(("at {0} s the picture outside the title's rectangle changed between the titled and the plain export ({1} a channel, {2} of the pixels), and those two exports differ by the title alone" -f (Format-Seconds $moment), (Format-Number $titleDiff.outsideMean '0.00'), (Format-Number ($titleDiff.outsideShare * 100) '0.000') + ' percent'))
            }
            if ($effectDiff.outsideMean -le 2.0) {
                $frameProblems.Add(("at {0} s the effect changed the picture by {1} a channel (full vs titled): {2} is not visible" -f (Format-Seconds $moment), (Format-Number $effectDiff.outsideMean '0.00'), $chosenEffect.id))
            }
        }

        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $evidenceNumbers = [ordered]@{
            moments    = $moments
            title_rect = $titleRect
            title      = $titleRows
            effect     = $effectRows
            control    = $controlRows
            effect_id  = $chosenEffect.id
            threshold  = 24
        }
        if ($problems.Count -eq 0 -and $frameProblems.Count -eq 0) {
            $first = $titleRows[0]
            $firstShare = (Format-Number ($first.insideShare * 100) '0.0') + ' percent of it'
            $detail = "title ink {0} inside {1},{2} {3}x{4} (clips.bounds): {5} a channel in, {6} out, {7} changed; effect {8} {9} a channel (full vs titled), {10} instants" -f
                $first.box, $titleRect.x, $titleRect.y, $titleRect.w, $titleRect.h, (Format-Number $first.inside '0.00'), (Format-Number $first.outside '0.00'), $firstShare, $chosenEffect.id, (Format-Number $effectRows[0].outside '0.00'), $moments.Count
            Add-Step -Name 'evidence' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $evidenceNumbers
        } else {
            Add-Step -Name 'evidence' -Status 'FAIL' -Detail ((@($problems) + @($frameProblems)) -join '; ') -Seconds $stepSeconds -Numbers $evidenceNumbers
        }
    }
} catch {
    $exception = $_.Exception.Message
    Write-Host "[ERROR] exception: $exception"
    $have = @($script:Steps | ForEach-Object { $_.name })
    foreach ($name in @('project', 'edit', 'bounds', 'export', 'verify', 'evidence')) {
        if ($have -notcontains $name) {
            Add-Step -Name $name -Status 'FAIL' -Detail ("exception in the API session: $exception")
        }
    }
} finally {
    if ($null -ne $session) {
        $ended = Stop-ApiSession -Session $session
        $script:Meta['session_exit'] = $ended.Exit
        $logPath = Join-Path $Out 'engine.log'
        Set-Content -LiteralPath $logPath -Value $ended.Log -Encoding UTF8
        if ($ended.Exit -ne 0) {
            Write-Host ("[LOG] the CLI exited {0}" -f $ended.Exit)
            Write-LogTail -Text $ended.Log
        }
    }
}

# =========================================================================
# result
# =========================================================================
# Every step of this run is on the page before the RESULT line. A step that is
# missing from the record is not silent: it is recorded as a FAIL that says it
# never decided. That is the guard behind the guard - the steps decide
# themselves, but an exception thrown while one of them was assembling its
# detail used to take the whole step with it, and the run then read as PASS
# with the steps behind it skipped. A step nobody can see is worse than a red
# one, because a reader takes its absence for a pass.
$have = @($script:Steps | ForEach-Object { $_.name })
foreach ($name in @('material', 'project', 'edit', 'bounds', 'export', 'verify', 'evidence')) {
    if ($have -notcontains $name) {
        Add-Step -Name $name -Status 'FAIL' -Detail 'this step never recorded a decision: an exception escaped it before it could say anything (see [ERROR] above)'
    }
}

$fails = @($script:Steps | Where-Object { $_.status -eq 'FAIL' })
$skips = @($script:Steps | Where-Object { $_.status -eq 'SKIP' })
$stated = $(if ($fails.Count -gt 0) { 'FAIL' } else { 'PASS' })
$exitCode = $(if ($fails.Count -gt 0) { 1 } elseif ($skips.Count -gt 0) { 2 } else { 0 })
$script:RunSeconds = ((Get-Date) - $script:RunStarted).TotalSeconds

Write-Host ''
Write-Host ("kept: {0}" -f $Out)
Write-Host ("[RESULT] stated={0} skipped={1} t={2}" -f $stated, $skips.Count, (Format-Seconds $script:RunSeconds))

$script:Meta['concluded'] = (Get-Date).ToString('o')
$document = [ordered]@{
    stated    = $stated
    skipped   = $skips.Count
    seconds   = [Math]::Round($script:RunSeconds, 3)
    exit_code = $exitCode
    meta      = $script:Meta
    steps     = $script:Steps
    notes     = $script:Notes
}
$document | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $Json -Encoding UTF8
Write-Host ("json: {0}" -f $Json)

exit $exitCode
