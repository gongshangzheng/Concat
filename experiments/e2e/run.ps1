#Requires -Version 5.1
<#
.SYNOPSIS
    The end-to-end acceptance of a Chinese voice-over, on Windows: material,
    transcription, gap candidates, the editorial cut, and a 10 s export.

.DESCRIPTION
    One command runs the whole line a Chinese read-aloud goes through:

      1. material   the short clip, the long clip, and the picture-wrapped copy
                    of the short one, each measured with ffprobe
      2. transcribe `vedit-speech`'s zh-transcribe over both clips: the hundred
                    millisecond per-character criterion on the short one (the
                    only clip here with a reference alignment), and "it heard
                    something" on the long one
      3. candidates the gap/silence/breath candidates (`speech.candidates`) from
                    the transcript and an envelope FFmpeg measures, on both
                    clips: count, no crossing a sentence, two runs identical,
                    precision and recall against the transcript itself
      4. cut        `editorial.cut` planned over every candidate, applied as one
                    batch (`edit.apply`), undone by exactly one `edit.undo`,
                    then put back
      5. captions   the subtitle lane on the short project, placed from the same
                    transcript before the cut ran: every cue a cut left covers
                    the speech of the characters it says (one frame), no
                    character a cut took out is in any cue, the cues do not
                    overlap, and a cut that deletes whole characters takes their
                    cue with them. Measured before step 6, which trims the
                    timeline - and the cues with it - to -Seconds
      6. export     the cut timeline trimmed to -Seconds, rendered
                    (`export.run`), and the file measured with ffprobe

    Each step prints one line:

      [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value>  t=<seconds>

    and the last line is `[RESULT] stated=PASS|FAIL skipped=N t=<seconds>`.
    Exit codes: 0 every step passed; 1 at least one FAIL; 2 nothing failed but
    something was skipped. A SKIP is always explicit and always says why: it is
    never a silent pass.

    Every intermediate file lands under -Out, which defaults to a fresh folder
    in %TEMP% and is never cleaned up by this script. Nothing large is written
    into the repository.

    See README.md beside this script for the criteria of each step, where the
    two inputs of step 3 come from, and the Windows traps this machine has
    already hit.

.PARAMETER Out
    Where every intermediate file lands (the two projects, the wrapped mp4, the
    transcripts, the envelopes, the export, the JSON). Default:
    %TEMP%\concat-e2e-<yyyyMMdd-HHmmss>.

.PARAMETER ConcatCli
    The CLI that speaks the API on stdin. Default: src\target\quick\concat-cli.exe.

.PARAMETER ZhTranscribe
    `vedit-speech`'s zh-transcribe example. Default:
    src\target\quick\examples\zh-transcribe.exe.

.PARAMETER ModelRoot
    The speech bundle zh-transcribe opens. Default: D:\models\vedit\speech-bundle.

.PARAMETER ShortWav
    The 20 s clip the 100 ms criterion is measured on (the only clip here with
    a reference alignment). Default: experiments\model-ab\fixtures\sample.wav.

.PARAMETER LongWav
    The longer Chinese read-aloud. Default:
    D:\concat-deps\planner-36\fixture\sample-long.wav. When the file is not
    there, the short clip is tiled eight times into <-Out>\sample-long.wav and
    the report says which one this run used.

.PARAMETER Reference
    The recorded alignment the 100 ms criterion compares against. Default:
    experiments\model-ab\results.json.

.PARAMETER Seconds
    The length of the timeline to export. Default: 10.

.PARAMETER Ffmpeg
    Default: D:\concat-deps\ffmpeg\bin\ffmpeg.exe.

.PARAMETER Ffprobe
    Default: D:\concat-deps\ffmpeg\bin\ffprobe.exe.

.PARAMETER TimeoutSec
    How long one wait may take - a call's reply, or the export's events.
    Default: 600.

.PARAMETER Build
    Build the two binaries first (dot-sources D:\concat-deps\build-env.ps1 and
    runs the two cargo builds in src\).

.PARAMETER BreakCaptions
    The reverse self-check of step 6, and never part of a normal run: after the
    captions have been measured, the last cue of the character-cut project is
    shortened by 200 ms, and the captions step has to fail, naming that cue and
    how far its speech now sticks out of it. Without this switch the step is
    decided by the caption lane as the cut left it.

.PARAMETER Json
    Where to write the machine-readable per-step result. Default:
    <-Out>\steps.json.

.PARAMETER Help
    Print this usage and stop.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File experiments\e2e\run.ps1 -Help

.EXAMPLE
    . D:\concat-deps\build-env.ps1
    $env:PATH = (@("$env:FFMPEG_DIR\bin") + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'
    .\experiments\e2e\run.ps1 -Build

.EXAMPLE
    .\experiments\e2e\run.ps1 -LongWav D:\clips\zh-long.wav -Out D:\e2e\run1
#>
[CmdletBinding()]
param(
    [string] $Out = '',
    [string] $ConcatCli = '',
    [string] $ZhTranscribe = '',
    [string] $ModelRoot = 'D:\models\vedit\speech-bundle',
    [string] $ShortWav = '',
    [string] $LongWav = 'D:\concat-deps\planner-36\fixture\sample-long.wav',
    [string] $Reference = '',
    [int] $Seconds = 10,
    [string] $Ffmpeg = '',
    [string] $Ffprobe = '',
    [int] $TimeoutSec = 600,
    [switch] $Build,
    [string] $Json = '',
    [switch] $BreakCaptions,
    [switch] $Help
)

# A native command's failure is read and judged here, never thrown: every
# command's output is inspected explicitly.
$ErrorActionPreference = 'Continue'

# concat-doc's tick: 705,600,000 to the second, in every project file.
$script:Ticks = 705600000
$script:FfmpegBin = 'D:\concat-deps\ffmpeg\bin'
# The short clip is the only one here with a reference alignment, so its hash is
# part of the criterion: another file would make the 100 ms number mean nothing.
$script:ShortSha256 = '8525e2b95a491ea7387d74c6958c4e5019154dbdb97a32f6f80e3bd863f90db9'
$script:BundleFileCount = 12
# Characters a caption cue holds in step 6. Eight, not a screenful: a cut that
# takes a word out has to be able to empty a cue, and a long cue would hide it.
$script:CueChars = 8
# How far a cue's end is shaved in the -BreakCaptions self-check, in seconds.
$script:BreakSeconds = 0.2

function Show-Usage {
    Write-Host @'
run.ps1 - the end-to-end acceptance of a Chinese voice-over, on Windows

  powershell -NoProfile -ExecutionPolicy Bypass -File experiments\e2e\run.ps1 [-Options]

  -Out <dir>          default: %TEMP%\concat-e2e-<yyyyMMdd-HHmmss> (never cleaned up)
  -ConcatCli <path>   default: <repo>\src\target\quick\concat-cli.exe
  -ZhTranscribe <p>   default: <repo>\src\target\quick\examples\zh-transcribe.exe
  -ModelRoot <dir>    default: D:\models\vedit\speech-bundle (the twelve files)
  -ShortWav <path>    default: <repo>\experiments\model-ab\fixtures\sample.wav
  -LongWav <path>     default: D:\concat-deps\planner-36\fixture\sample-long.wav
                      (tiled from -ShortWav when it is not there)
  -Reference <path>   default: <repo>\experiments\model-ab\results.json
  -Seconds <n>        default: 10 (the exported timeline)
  -Ffmpeg <path>      default: D:\concat-deps\ffmpeg\bin\ffmpeg.exe
  -Ffprobe <path>     default: D:\concat-deps\ffmpeg\bin\ffprobe.exe
  -TimeoutSec <n>     default: 600 (one wait)
  -Build              build concat-cli and zh-transcribe first
  -Json <path>        default: <-Out>\steps.json (machine-readable per step)
  -BreakCaptions      reverse self-check of the captions step: shave the last
                      cue by 200 ms and require the step to fail (never a
                      normal run)
  -Help               this text

  Six steps: material, transcribe, candidates, cut, captions, export.
  Each prints [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value> t=<s>;
  the last line is [RESULT] stated=PASS|FAIL skipped=N t=<s>.
  Exit codes: 0 all passed, 1 a FAIL, 2 nothing failed but a step was skipped.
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

function Add-Step {
    param(
        [string] $Name,
        [string] $Status,
        [string] $Detail,
        [double] $Seconds = 0.0,
        $Numbers = $null
    )
    if ($null -eq $Numbers) { $Numbers = [ordered]@{} }
    $record = [pscustomobject]@{
        name    = $Name
        status  = $Status
        detail  = $Detail
        seconds = [Math]::Round($Seconds, 3)
        numbers = $Numbers
    }
    # One record a step: a step that is decided twice (once in the branch that
    # failed, once by the guard after it) must not be counted twice in the
    # RESULT line.
    $at = -1
    for ($index = 0; $index -lt $script:Steps.Count; $index++) {
        if ($script:Steps[$index].name -eq $Name) { $at = $index; break }
    }
    if ($at -ge 0) { $script:Steps[$at] = $record } else { $script:Steps.Add($record) }
    # Printed once: a step decided twice (in the branch that failed, then again by
    # the guard after it) is one line on the screen and one record in the JSON.
    if ($at -lt 0 -or $script:Printed[$Name] -ne $Status) {
        $script:Printed[$Name] = $Status
        Write-Host ("[STEP] {0} {1} {2}  t={3}" -f $Name, $Status, $Detail, (Format-Seconds $Seconds))
    }
}

function Format-Seconds {
    param([double] $Value)
    return $Value.ToString('0.000', [System.Globalization.CultureInfo]::InvariantCulture)
}

function Format-Number {
    param([double] $Value, [string] $Format = '0.00')
    return $Value.ToString($Format, [System.Globalization.CultureInfo]::InvariantCulture)
}

# ----- native commands -----------------------------------------------------

# One argument per array element, quoted the way CreateProcess reads them back:
# an empty argument and one with a space or a quote in it need the quotes, and
# everything else is passed through as it is.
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
# would turn a Chinese transcript read back from zh-transcribe into mojibake,
# and the report quotes that text.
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

# The sha256 of a file's bytes, from the framework rather than from a cmdlet:
# `Get-FileHash` is a command the PowerShell module system has to have loaded,
# and in a bare child shell (`powershell -NoProfile -File`, a cut-down
# `$PSModulePath`, no auto-loading) it is not there - a
# CommandNotFoundException, and with it the number every criterion here rests
# on. This is language and .NET only: no cmdlet, not even `New-Object`, and
# `ComputeHash` reads the stream in its own chunks, so a large export costs no
# more memory than a small one. The contract is unchanged: a missing file is
# '', everything else is lower-case hex.
function Get-Sha256 {
    param([string] $Path)
    if (-not [System.IO.File]::Exists($Path)) { return '' }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        return ([System.BitConverter]::ToString($sha.ComputeHash($stream)) -replace '-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Get-Lines {
    param([string] $Text)
    return @($Text -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 })
}

# ----- ffprobe -------------------------------------------------------------

# One number out of ffprobe's "no wrappers, no keys, one value a line" output.
function Invoke-Ffprobe {
    param([string[]] $Entries, [string] $Format, [string[]] $Extra, [string] $File)
    $arguments = @('-v', 'error') + $Extra + @('-show_entries', $Entries, '-of', $Format, $File)
    return (Invoke-Process -Exe $script:Ffprobe -Arguments $arguments -TimeoutSec 120)
}

function Get-MediaSummary {
    param([string] $File)
    $summary = [ordered]@{
        path    = $File
        size    = $(if (Test-Path -LiteralPath $File) { (Get-Item -LiteralPath $File).Length } else { 0 })
        seconds = -1.0
        video   = ''
        audio   = ''
        rate    = 0
        channels = 0
        codec   = ''
        pix_fmt = ''
        width   = 0
        height  = 0
        ok      = $false
    }
    if (-not (Test-Path -LiteralPath $File)) { return [pscustomobject]$summary }
    $duration = Invoke-Ffprobe -Entries 'format=duration' -Format 'default=noprint_wrappers=1:nokey=1' -Extra @() -File $File
    if ($duration.Exit -eq 0) {
        $parsed = 0.0
        $text = (@(Get-Lines $duration.Out) | Select-Object -First 1)
        if ($text -and [double]::TryParse($text.Trim(), [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$parsed)) {
            $summary.seconds = $parsed
        }
    }
    $video = Invoke-Ffprobe -Entries 'stream=codec_name,width,height,pix_fmt' -Format 'csv=p=0' -Extra @('-select_streams', 'v:0') -File $File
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
    $summary.ok = ($summary.seconds -ge 0 -and $summary.audio -ne '')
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
# code page, and a Chinese path would arrive mangled).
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
# "System.Object[]", which edit.apply then refuses. The depth is cheap; the
# truncated batch is not.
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
    if ($null -ne $Params) { $call['params'] = $Params }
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

# Reads the session's stdout until the job ends, keeping its progress. Returns
# the ending event, or a note that it never came.
function Wait-Job {
    param($Session, [string] $Job, [string] $Done = 'export.done', [string] $Failed = 'export.failed', [string] $Progress = 'export.progress')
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
            if ($message.method -eq $Progress) {
                $last = $message.params
                if ($null -ne $last.PSObject.Properties['frame']) { $frames = [int]$last.frame }
                continue
            }
            if ($message.params -and $message.params.job -eq $Job) {
                if ($message.method -eq $Done) { return [pscustomobject]@{ Kind = 'done'; Event = $message; Last = $last; Frames = $frames } }
                if ($message.method -eq $Failed) { return [pscustomobject]@{ Kind = 'failed'; Event = $message; Last = $last; Frames = $frames } }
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
    if ($Reply.error.PSObject.Properties['data'] -and $Reply.error.data.PSObject.Properties['code']) { $code = "$($Reply.error.data.code)" }
    return ("$code " + "$($Reply.error.message)").Trim()
}

function Test-ApiError {
    param($Reply)
    if ($null -eq $Reply) { return $true }
    return ($null -ne $Reply.PSObject.Properties['error'])
}

function Write-LogTail {
    param([string] $Text, [int] $Lines = 8)
    if ([string]::IsNullOrWhiteSpace($Text)) { Write-Host '[LOG] (the engine log was empty)'; return }
    $kept = @(Get-Lines $Text | Select-Object -Last $Lines)
    foreach ($line in $kept) { Write-Host "[LOG] $line" }
}

# The timeline's length in seconds, from the project document a reply carries:
# the furthest end any clip on it reaches. A cut splits clips and ripples them,
# so this is read from the document rather than from one clip's arithmetic.
function Get-TimelineSeconds {
    param($Project)
    $latest = 0.0
    if ($null -ne $Project -and $null -ne $Project.PSObject.Properties['items'] -and $null -ne $Project.items) {
        foreach ($item in $Project.items.PSObject.Properties) {
            $end = [double]$item.Value.start + [double]$item.Value.len
            if ($end -gt $latest) { $latest = $end }
        }
    }
    return $latest / $script:Ticks
}

# The clip whose end is furthest along the timeline: the one a trim of the tail
# has to take the seconds off.
function Get-LastClip {
    param($Project)
    $best = $null
    $bestEnd = -1.0
    if ($null -ne $Project -and $null -ne $Project.PSObject.Properties['items'] -and $null -ne $Project.items) {
        foreach ($item in $Project.items.PSObject.Properties) {
            $start = [double]$item.Value.start / $script:Ticks
            $len = [double]$item.Value.len / $script:Ticks
            $end = $start + $len
            if ($end -gt $bestEnd) {
                $bestEnd = $end
                $best = [pscustomobject]@{
                    id    = $item.Name
                    start = $start
                    len   = $len
                    end   = $end
                    lane  = "$($item.Value.lane)"
                    startTicks = [double]$item.Value.start
                    lenTicks   = [double]$item.Value.len
                }
            }
        }
    }
    return $best
}

# ----- the envelope, measured on the caller's side --------------------------

# `speech.candidates` does not decode: the energy envelope arrives measured. It
# is FFmpeg's RMS of 10 ms blocks here, one point a block, in dBFS.
#
# FFmpeg prints `-inf` for a window of digital silence; it is written as
# vedit-audio's own floor (-120 dBFS) so every point is a finite level, because
# a non-finite one makes the API refuse the whole envelope (naming the point,
# which is deliberate).
function New-Envelope {
    param([string] $File, [string] $Out, [int] $Rate)
    $stats = Join-Path $Out 'astats.txt'
    if (Test-Path -LiteralPath $stats) { Remove-Item -LiteralPath $stats -Force }
    $samples = [int]($Rate / 100)                 # 10 ms of sound at `Rate`
    $chain = "aresample=$Rate,asetnsamples=n=$samples`:p=0,astats=metadata=1`:reset=1,ametadata=mode=print`:key=lavfi.astats.Overall.RMS_level`:file=$([System.IO.Path]::GetFileName($stats))"
    $made = Invoke-Process -Exe $script:Ffmpeg -TimeoutSec ($TimeoutSec) -WorkingDirectory $Out -Arguments @(
        '-v', 'error', '-nostdin', '-i', $File, '-map', '0:a:0', '-af', $chain, '-f', 'null', '-'
    )
    if ($made.Exit -ne 0 -or -not (Test-Path -LiteralPath $stats)) {
        return [pscustomobject]@{
            Ok    = $false
            Why   = ("ffmpeg could not measure {0} (exit {1}): {2}" -f $File, $made.Exit, (($made.Err, $made.Out) -join ' ').Trim())
            Value = $null
            Points = 0
        }
    }
    $points = New-Object System.Collections.Generic.List[object]
    $at = $null
    $culture = [System.Globalization.CultureInfo]::InvariantCulture
    foreach ($line in (Get-Content -LiteralPath $stats)) {
        if ($line -match 'pts_time:\s*(-?[0-9]+(?:\.[0-9]+)?)') {
            $at = [double]::Parse($matches[1], $culture) * 1000.0
            continue
        }
        if ($null -eq $at) { continue }
        if ($line -match 'RMS_level=(-?[0-9]+(?:\.[0-9]+)?|-inf)') {
            if ($matches[1] -eq '-inf') { $db = -120.0 }
            else { $db = [double]::Parse($matches[1], $culture) }
            $points.Add([ordered]@{ atMs = [Math]::Round($at, 3); db = [Math]::Round($db, 3) })
            $at = $null
        }
    }
    if ($points.Count -eq 0) {
        return [pscustomobject]@{ Ok = $false; Why = "$File has no sound to measure"; Value = $null; Points = 0 }
    }
    return [pscustomobject]@{
        Ok    = $true
        Why   = ''
        Points = $points.Count
        Value = [ordered]@{
            source   = "ffmpeg astats 10ms: $chain"
            rateHz   = $Rate
            windowMs = 10.0
            hopMs    = 10.0
            points   = $points
        }
    }
}

# ----- reading a JSON file a run wrote -------------------------------------

function Read-JsonFile {
    param([string] $Path, [string] $What)
    if (-not (Test-Path -LiteralPath $Path)) {
        return [pscustomobject]@{ Ok = $false; Why = "$What $Path is not there"; Value = $null }
    }
    try {
        # -Encoding UTF8: PowerShell 5.1 reads a file without a byte order mark as
        # the console's code page otherwise, and a Chinese transcript then reads
        # as mojibake - which parses as broken JSON, not as text.
        $value = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        return [pscustomobject]@{ Ok = $false; Why = "$What $Path is not JSON: $($_.Exception.Message)"; Value = $null }
    }
    return [pscustomobject]@{ Ok = $true; Why = ''; Value = $value }
}

# ----- the candidate audit -------------------------------------------------

# The sentences a reply's identity lists, read onto each character: a character
# belongs to the sentence whose spoken time holds its middle. Punctuation takes
# no time and sits at the end of the character before it, so its middle is the
# boundary and it lands in the sentence it closes.
function Get-SentenceOfChar {
    param($Chars, $Sentences)
    $map = New-Object 'int[]' $Chars.Count
    for ($index = 0; $index -lt $Chars.Count; $index++) {
        $middle = ([double]$Chars[$index].startMs + [double]$Chars[$index].endMs) / 2.0
        $found = -1
        for ($sentence = 0; $sentence -lt $Sentences.Count; $sentence++) {
            if ($middle -ge ([double]$Sentences[$sentence].startMs - 0.001) -and
                $middle -le ([double]$Sentences[$sentence].endMs + 0.001)) {
                $found = $sentence
                break
            }
        }
        $map[$index] = $found
    }
    return , $map
}

# How much of [start, end) a candidate of one kind covers, in milliseconds: the
# union of its spans, not their sum, because two of them may meet.
function Get-CoveredMs {
    param([double] $Start, [double] $End, $Candidates, [string[]] $Kinds)
    $spans = @($Candidates |
            Where-Object { $Kinds -contains "$($_.kind)" } |
            ForEach-Object { [pscustomobject]@{ s = [double]$_.source.startMs; e = [double]$_.source.endMs } } |
            Where-Object { $_.e -gt $Start -and $_.s -lt $End } |
            Sort-Object s)
    $covered = 0.0
    $reached = $Start
    foreach ($span in $spans) {
        $from = [Math]::Max($span.s, $reached)
        $to = [Math]::Min($span.e, $End)
        if ($to -gt $from) {
            $covered += $to - $from
            $reached = $to
        }
    }
    return $covered
}

# The four criteria of step 3, computed from the reply and the transcript it was
# computed from: the shape of every candidate, the sentences it stays inside,
# the precision and recall against the transcript's own holes, and whether two
# identical calls answer identically.
#
# Precision: of the pause and silence candidates, the share whose `source` presses
# no character (no overlap over 1 ms). Recall: of the holes between two adjacent
# characters long enough to be a candidate (the reply's own `limits`, not a
# number written here), the share a candidate covers by at least 90%. A breath is
# excluded from both: nothing here has a real breath to calibrate the dB band
# against, so a breath is audited for its shape only.
function Measure-Candidates {
    param($Report, $Transcript, [double] $MediaSeconds)

    $problems = New-Object System.Collections.Generic.List[string]
    $candidates = @($Report.candidates)
    $sentences = @($Report.identity.sentences)
    $chars = @($Transcript.chars)
    $limits = $Report.limits
    $minPause = [double]$limits.minPauseMs
    $minSilence = [double]$limits.minSilenceMs

    $kinds = @{}
    foreach ($candidate in $candidates) {
        $kind = "$($candidate.kind)"
        $kinds[$kind] = 1 + [int]($kinds[$kind])
    }

    # ---- the shape of every candidate, and the sentence it must not leave ----
    foreach ($candidate in $candidates) {
        $kind = "$($candidate.kind)"
        $from = [double]$candidate.source.startMs
        $to = [double]$candidate.source.endMs
        if (@('pause', 'silence', 'breath') -notcontains $kind) {
            $problems.Add("kind '$kind' is not one of the three")
            continue
        }
        if ($to -le $from) { $problems.Add("$kind $from-$to ms does not last") }
        if ($to -gt ($MediaSeconds * 1000.0 + 50.0)) { $problems.Add("$kind $from-$to ms reaches past the media ($($MediaSeconds)s)") }
        if ($null -ne $candidate.suggested) {
            if ([double]$candidate.suggested.startMs -lt $from -or [double]$candidate.suggested.endMs -gt $to) {
                $problems.Add("$kind suggests outside its own source")
            }
        }
        if ($kind -eq 'breath' -and $null -eq $candidate.energyDb) { $problems.Add('a breath carries no level') }
        if ($sentences.Count -gt 0) {
            if ([int]$candidate.sentence -lt 0 -or [int]$candidate.sentence -ge $sentences.Count) {
                $problems.Add("$kind names sentence $($candidate.sentence), of $($sentences.Count)")
            }
            $covered = 0
            foreach ($sentence in $sentences) {
                $overlap = [Math]::Min($to, [double]$sentence.endMs) - [Math]::Max($from, [double]$sentence.startMs)
                if ($overlap -gt 0.001) { $covered++ }
            }
            if ($covered -gt 1) { $problems.Add("$kind $from-$to ms covers the spoken time of $covered sentences") }
        }
    }

    # ---- precision: a gap candidate that presses a character is a bad cut ----
    $scored = @($candidates | Where-Object { @('pause', 'silence') -contains "$($_.kind)" })
    $clean = 0
    $dirty = New-Object System.Collections.Generic.List[string]
    foreach ($candidate in $scored) {
        $from = [double]$candidate.source.startMs
        $to = [double]$candidate.source.endMs
        $worst = 0.0
        $pressed = ''
        foreach ($char in $chars) {
            $overlap = [Math]::Min($to, [double]$char.endMs) - [Math]::Max($from, [double]$char.startMs)
            if ($overlap -gt $worst) { $worst = $overlap; $pressed = "$($char.ch)" }
        }
        if ($worst -le 1.0) { $clean++ }
        else { $dirty.Add(("{0} {1}-{2} ms presses {3} by {4} ms" -f $candidate.kind, [Math]::Round($from, 1), [Math]::Round($to, 1), $pressed, [Math]::Round($worst, 1))) }
    }
    $precision = $(if ($scored.Count -eq 0) { 0.0 } else { $clean / $scored.Count })

    # ---- recall: every hole long enough to be a candidate has to be found ----
    $sentenceOf = Get-SentenceOfChar -Chars $chars -Sentences $sentences
    $eligible = 0
    $matched = 0
    $matchedDeclaredKind = 0
    $misses = New-Object System.Collections.Generic.List[string]
    for ($index = 0; $index -lt $chars.Count - 1; $index++) {
        $holeStart = [double]$chars[$index].endMs
        $holeEnd = [double]$chars[$index + 1].startMs
        $hole = $holeEnd - $holeStart
        if ($hole -le 0) { continue }
        $sameSentence = ($sentenceOf[$index] -ge 0) -and ($sentenceOf[$index] -eq $sentenceOf[$index + 1])
        # The kind the method gives a hole of this length - its own module doc:
        # inside a sentence a pause runs from min_pause_ms to min_silence_ms and a
        # longer one is a silence; between two sentences only a silence counts.
        if ($sameSentence) {
            $declared = $(if ($hole -ge $minSilence) { 'silence' } elseif ($hole -ge $minPause) { 'pause' } else { '' })
        } else {
            $declared = $(if ($hole -ge $minSilence) { 'silence' } else { '' })
        }
        if (-not $declared) { continue }
        $eligible++
        $covered = Get-CoveredMs -Start $holeStart -End $holeEnd -Candidates $candidates -Kinds @('pause', 'silence')
        $coveredDeclared = Get-CoveredMs -Start $holeStart -End $holeEnd -Candidates $candidates -Kinds @($declared)
        $hit = ($covered / $hole) -ge 0.90
        $hitDeclared = ($coveredDeclared / $hole) -ge 0.90
        if ($hit) { $matched++ }
        if ($hitDeclared) { $matchedDeclaredKind++ }
        if (-not $hit) {
            $misses.Add(("{0} {1}-{2} ms ({3} ms, {4}) covered {5}%" -f
                    $(if ($sameSentence) { "in-sentence hole" } else { "between-sentence hole" }),
                    [Math]::Round($holeStart, 1), [Math]::Round($holeEnd, 1), [Math]::Round($hole, 1),
                    $declared, [Math]::Round(100.0 * $covered / $hole, 0)))
        }
    }
    $recall = $(if ($eligible -eq 0) { 0.0 } else { $matched / $eligible })
    $recallDeclared = $(if ($eligible -eq 0) { 0.0 } else { $matchedDeclaredKind / $eligible })

    return [pscustomobject]@{
        Problems       = $problems
        Candidates     = $candidates
        Kinds          = $kinds
        Sentences      = $sentences
        Chars          = $chars
        Limits         = $limits
        Scored         = $scored.Count
        Clean          = $clean
        Precision      = $precision
        Dirty          = $dirty
        Eligible       = $eligible
        Matched        = $matched
        Recall         = $recall
        RecallDeclared = $recallDeclared
        Misses         = $misses
    }
}

function Format-Kinds {
    param($Kinds)
    return (($Kinds.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ')
}

# ----- the caption audit ---------------------------------------------------

# The segments the caption lane is placed from: the transcript's own characters,
# `-PerCue` a cue, cut where the count runs out.
#
# A character out of the transcript's own list is the point of writing the
# segments here rather than letting the placement split them: a segment that
# carries no words is laid down as it is (concat-api's `resplit` leaves it
# whole), so one segment is one cue, and which characters a cue says - and when
# each of them is said - is known on this side without reading it back out of
# the title.
function New-CaptionSegments {
    param($Transcript, [int] $PerCue = 8)
    $chars = @($Transcript.chars)
    $segments = New-Object System.Collections.Generic.List[object]
    for ($from = 0; $from -lt $chars.Count; $from += $PerCue) {
        $to = [Math]::Min($from + $PerCue, $chars.Count) - 1
        $text = ''
        for ($index = $from; $index -le $to; $index++) { $text += "$($chars[$index].ch)" }
        if ($text.Trim().Length -eq 0) { continue }
        $segments.Add([ordered]@{
                start = [double]$chars[$from].startMs / 1000.0
                end   = [double]$chars[$to].endMs / 1000.0
                text  = $text
            })
    }
    return , $segments.ToArray()
}

# Every cue the project's caption lanes hold, as `captions.list` gives them:
# id, lane, [start, end) on the timeline in seconds, and the text.
function Get-CaptionCues {
    param($Session, [string] $Path, [int] $TimeoutMs = 60000)
    $reply = Invoke-Api -Session $Session -Method 'captions.list' -Params ([ordered]@{ path = $Path }) -TimeoutMs $TimeoutMs
    if (Test-ApiError $reply) {
        return [pscustomobject]@{ Ok = $false; Why = ('captions.list: ' + (Format-ErrorReply $reply)); Cues = @() }
    }
    return [pscustomobject]@{ Ok = $true; Why = ''; Cues = @($reply.result) }
}

# The windows a plan takes out, in milliseconds on the transcript's own clock.
# A plan's cuts are times on the timeline it was planned from, and the timeline
# of a project whose clip the transcript came from starts at that clip - zero
# here, since the wrapped clip is placed at zero.
function Get-CutWindows {
    param($Plan)
    $windows = New-Object System.Collections.Generic.List[object]
    foreach ($cut in @($Plan.cuts)) {
        $windows.Add([pscustomobject]@{
                lo   = [double]$cut.start * 1000.0
                hi   = [double]$cut.end * 1000.0
                text = "$($cut.text)"
            })
    }
    return , $windows.ToArray()
}

# What the cuts take out before an instant: the sum of the parts of each window
# that lie before it, so an instant inside a window is measured to the window's
# start rather than past its end. This is the arithmetic the plan itself moves a
# cue's start and end by, and the criterion is that the cue ends up there.
function Get-RemovedBeforeMs {
    param($Windows, [double] $Ms)
    $total = 0.0
    foreach ($window in $Windows) {
        $part = [Math]::Min($Ms, $window.hi) - $window.lo
        if ($part -gt 0) { $total += $part }
    }
    return $total
}

# Which characters the windows take out: a character with a length of its own
# goes when a window overlaps it, punctuation - which takes no time of its own -
# when its instant falls inside one. The same rule the plan reads its own
# `cuts[].text` with, so the two can be compared.
function Get-DeletedChars {
    param($Transcript, $Windows)
    $chars = @($Transcript.chars)
    $deleted = New-Object 'bool[]' $chars.Count
    for ($index = 0; $index -lt $chars.Count; $index++) {
        $from = [double]$chars[$index].startMs
        $to = [double]$chars[$index].endMs
        foreach ($window in $Windows) {
            if ($from -eq $to) {
                if ($window.lo -lt $from -and $from -le $window.hi) { $deleted[$index] = $true; break }
            } elseif ($window.lo -lt $to -and $from -lt $window.hi) {
                $deleted[$index] = $true
                break
            }
        }
    }
    return , $deleted
}

# The characters of a cue, found again in the transcript, and how far the cue is
# from covering them after the cut.
#
# A cue is a run of the transcript's characters - it was placed from one - so it
# is looked up as a run, and of several identical runs the one whose spoken time
# lies nearest the cue is taken (the rule the plan itself matches a cue's words
# with). From there every character's time is moved onto the cut timeline and
# compared with the cue's own [start, end): the cue has to hold what is said,
# and holding more than that is what a caption is for.
function Measure-Captions {
    param($Transcript, $Before, $After, $Windows, [double] $FrameMs, [string] $Where)

    # Counted before anything else looks at it: `-Before` is the cues as they
    # were, and a loop below uses `$earlier` rather than `$before` so the
    # parameter is not shadowed by case alone.
    $beforeCount = @($Before).Count
    $chars = @($Transcript.chars)
    $hay = @($chars | ForEach-Object { "$($_.ch)" })
    $deleted = Get-DeletedChars -Transcript $Transcript -Windows $Windows
    $taken = @(0..($chars.Count - 1) | Where-Object { $deleted[$_] })

    $worst = 0.0
    $worstCue = ''
    $matched = 0
    $residual = New-Object System.Collections.Generic.List[string]
    $untraceable = New-Object System.Collections.Generic.List[string]
    $breakdown = New-Object System.Collections.Generic.List[string]

    foreach ($cue in @($After)) {
        $text = "$($cue.text)"
        $needle = @($text.ToCharArray() | Where-Object { -not [char]::IsWhiteSpace($_) } | ForEach-Object { [string]$_ })
        if ($needle.Count -eq 0) { continue }
        $cueStart = [double]$cue.start * 1000.0
        $cueEnd = [double]$cue.end * 1000.0
        $middle = ($cueStart + $cueEnd) / 2.0
        $bestAt = -1
        $bestOff = 0.0
        for ($start = 0; $start + $needle.Count -le $hay.Count; $start++) {
            $same = $true
            for ($index = 0; $index -lt $needle.Count; $index++) {
                if ($hay[$start + $index] -ne $needle[$index]) { $same = $false; break }
            }
            if (-not $same) { continue }
            $from = [double]$chars[$start].startMs
            $to = [double]$chars[$start + $needle.Count - 1].endMs
            $movedFrom = $from - (Get-RemovedBeforeMs -Windows $Windows -Ms $from)
            $movedTo = $to - (Get-RemovedBeforeMs -Windows $Windows -Ms $to)
            $off = [Math]::Abs((($movedFrom + $movedTo) / 2.0) - $middle)
            if ($bestAt -lt 0 -or $off -lt $bestOff) { $bestOff = $off; $bestAt = $start }
        }
        if ($bestAt -lt 0) {
            $untraceable.Add(("cue {0} says {1}, and that is no run of the transcript's {2} characters" -f $cue.id, $text, $chars.Count))
            continue
        }
        $matched++
        # The cue has to hold the whole run: its [start, end) has to begin at or
        # before the run's first character and end at or after its last. An
        # interior character starting after the cue's own start says nothing
        # about whether the cue covers what it says, so the run is measured as
        # a run and not character by character.
        $runFrom = [double]::MaxValue
        $runTo = [double]::MinValue
        foreach ($index in 0..($needle.Count - 1)) {
            $at = $bestAt + $index
            if ($deleted[$at]) {
                $residual.Add(("cue {0} {1} still says {2}, which the cut took out at {3} ms" -f
                        $cue.id, $text, $hay[$at], (Format-Number ([double]$chars[$at].startMs) '0.0')))
                break
            }
            $from = [double]$chars[$at].startMs - (Get-RemovedBeforeMs -Windows $Windows -Ms ([double]$chars[$at].startMs))
            $to = [double]$chars[$at].endMs - (Get-RemovedBeforeMs -Windows $Windows -Ms ([double]$chars[$at].endMs))
            if ($from -lt $runFrom) { $runFrom = $from }
            if ($to -gt $runTo) { $runTo = $to }
        }
        $deviation = 0.0
        if ($runFrom -ne [double]::MaxValue) {
            $deviation = [Math]::Max([Math]::Max($runFrom - $cueStart, $runTo - $cueEnd), 0.0)
        }
        if ($deviation -gt $FrameMs) {
            $breakdown.Add(("cue {0} {1} {2:F3}-{3:F3} s does not hold its speech: {4} ms" -f
                    $cue.id, $text, [double]$cue.start, [double]$cue.end, (Format-Number $deviation '0.0')))
        }
        if ($deviation -gt $worst) { $worst = $deviation; $worstCue = "$($cue.id) $text" }
    }

    # Two cues over one instant is two lines of text in one place: the cue that
    # comes first has to end before the next begins.
    $ordered = @($After | Sort-Object { [double]$_.start })
    $overlaps = 0
    $pairs = New-Object System.Collections.Generic.List[string]
    for ($index = 1; $index -lt $ordered.Count; $index++) {
        $earlier = $ordered[$index - 1]
        $now = $ordered[$index]
        if ([double]$now.start -lt ([double]$earlier.end - 0.001)) {
            $overlaps++
            $pairs.Add(("{0} {1:F3}-{2:F3} s overlaps {3} {4:F3}-{5:F3} s" -f
                    $earlier.id, [double]$earlier.start, [double]$earlier.end, $now.id, [double]$now.start, [double]$now.end))
        }
    }

    return [pscustomobject]@{
        Where        = $Where
        Before       = $beforeCount
        After        = @($After).Count
        Matched      = $matched
        Deleted      = $taken.Count
        DeletedText  = (($taken | ForEach-Object { $hay[$_] }) -join '')
        Untraceable  = $untraceable
        Residual     = $residual
        Breakdown    = $breakdown
        Overlaps     = $overlaps
        OverlapPairs = $pairs
        WorstMs      = $worst
        WorstCue     = $worstCue
    }
}

# ----- usage and defaults ---------------------------------------------------

if ($Help) {
    Show-Usage
    exit 0
}

$script:RunStarted = Get-Date

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $ConcatCli) { $ConcatCli = Join-Path $repo 'src\target\quick\concat-cli.exe' }
if (-not $ZhTranscribe) { $ZhTranscribe = Join-Path $repo 'src\target\quick\examples\zh-transcribe.exe' }
if (-not $ShortWav) { $ShortWav = Join-Path $repo 'experiments\model-ab\fixtures\sample.wav' }
if (-not $Reference) { $Reference = Join-Path $repo 'experiments\model-ab\results.json' }
if (-not $Ffmpeg) { $Ffmpeg = Join-Path $script:FfmpegBin 'ffmpeg.exe' }
if (-not $Ffprobe) { $Ffprobe = Join-Path $script:FfmpegBin 'ffprobe.exe' }
if (-not $Out) { $Out = Join-Path $env:TEMP ('concat-e2e-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
if (-not $Json) { $Json = Join-Path $Out 'steps.json' }

Write-Host 'concat-e2e: the Chinese voice-over, from material to a 10 s export'
Write-Host ("  concat-cli : {0}" -f $ConcatCli)
Write-Host ("  zh-trans.  : {0}" -f $ZhTranscribe)
Write-Host ("  models     : {0}" -f $ModelRoot)
Write-Host ("  short      : {0}" -f $ShortWav)
Write-Host ("  long       : {0}" -f $LongWav)
Write-Host ("  out        : {0}" -f $Out)
Write-Host ''

# ----- -Build: the two binaries this asks for ------------------------------

if ($Build) {
    Write-Host '[build] the two binaries this run needs'
    $buildEnv = 'D:\concat-deps\build-env.ps1'
    if (-not (Test-Path -LiteralPath $buildEnv)) {
        Write-Host ("[ERROR] {0} is not there, so -Build cannot put MSVC on PATH; build by hand (see README.md)" -f $buildEnv)
        exit 1
    }
    . $buildEnv
    $env:PATH = (@("$env:FFMPEG_DIR\bin") + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'
    $env:CARGO_BUILD_JOBS = '4'
    $source = Join-Path $repo 'src'
    foreach ($build in @(
            @('build', '--profile', 'quick', '-p', 'concat-cli'),
            @('build', '--profile', 'quick', '-p', 'vedit-speech', '--example', 'zh-transcribe'))) {
        $started = Get-Date
        $made = Invoke-Process -Exe 'cargo' -Arguments $build -TimeoutSec 5400 -WorkingDirectory $source
        $elapsed = ((Get-Date) - $started).TotalSeconds
        if ($made.Exit -ne 0) {
            Write-Host ("[ERROR] cargo {0} exited {1} after {2} s" -f ($build -join ' '), $made.Exit, (Format-Seconds $elapsed))
            Write-LogTail -Text (($made.Err, $made.Out) -join "`n") -Lines 20
            exit 1
        }
        Write-Host ("[build] cargo {0}: {1} s" -f ($build -join ' '), (Format-Seconds $elapsed))
    }
    Write-Host ''
}

# ----- preflight -----------------------------------------------------------

$missing = New-Object System.Collections.Generic.List[string]

if (-not (Test-Path -LiteralPath $ConcatCli)) {
    $missing.Add(("{0} is not there - build it: . D:\concat-deps\build-env.ps1; cd <repo>\src; `$env:CARGO_BUILD_JOBS=4; cargo build --profile quick -p concat-cli" -f $ConcatCli))
}
if (-not (Test-Path -LiteralPath $ZhTranscribe)) {
    $missing.Add(("{0} is not there - build it: cd <repo>\src; cargo build --profile quick -p vedit-speech --example zh-transcribe" -f $ZhTranscribe))
}
if (-not (Test-Path -LiteralPath $ModelRoot)) {
    $missing.Add(("{0} is not there - the speech bundle (sensevoice-small\ + fa-zh\, twelve files); see README.md" -f $ModelRoot))
} else {
    $bundleList = @(Get-ChildItem -LiteralPath $ModelRoot -Recurse -File)
    if ($bundleList.Count -ne $script:BundleFileCount) {
        $missing.Add(("{0} holds {1} files, the bundle is {2} (sensevoice-small\ + fa-zh\)" -f $ModelRoot, $bundleList.Count, $script:BundleFileCount))
    }
}
if (-not (Test-Path -LiteralPath $Ffmpeg) -or -not (Test-Path -LiteralPath $Ffprobe)) {
    $missing.Add(("ffmpeg and ffprobe are needed from {0}" -f $script:FfmpegBin))
}
if (-not (Test-Path -LiteralPath $ShortWav)) {
    $missing.Add(("-ShortWav {0} is not there" -f $ShortWav))
}
if (-not (Test-Path -LiteralPath $Reference)) {
    $missing.Add(("-Reference {0} is not there" -f $Reference))
}
if ($missing.Count -gt 0) {
    foreach ($what in $missing) { Write-Host "[ERROR] $what" }
    exit 1
}

# The FFmpeg DLLs are not beside a development build's exe: without this folder
# on PATH the program never reaches main (STATUS_DLL_NOT_FOUND, 0xC0000135).
$onPath = @($env:PATH -split ';' | Where-Object { $_.Trim().TrimEnd('\') -ieq $script:FfmpegBin })
if ($onPath.Count -eq 0) {
    Write-Host ("[ERROR] {0} is not on PATH. The development build finds its FFmpeg DLLs there and nowhere else, and without it every exe here dies at launch with 0xC0000135 before main. Run: . D:\concat-deps\build-env.ps1; `$env:PATH = (@(`"`$env:FFMPEG_DIR\bin`") + (`$env:PATH -split ';' | Where-Object {{ `$_ }}) -join ';'" -f $script:FfmpegBin)
    exit 1
}

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$projectRoot = Join-Path $Out 'project'
New-Item -ItemType Directory -Force -Path $projectRoot | Out-Null

$script:Meta = [ordered]@{
    started    = $script:RunStarted.ToString('o')
    concluded  = ''
    out        = $Out
    concat_cli = $ConcatCli
    zh_transcribe = $ZhTranscribe
    model_root = $ModelRoot
    short_wav  = $ShortWav
    long_wav   = $LongWav
    reference  = $Reference
    seconds    = $Seconds
    timeout_sec = $TimeoutSec
    ffmpeg     = $Ffmpeg
    ffprobe    = $Ffprobe
    repo       = $repo
    built      = [bool]$Build
}
$script:Numbers = [ordered]@{}
$script:LongSynth = $false
$script:ShortTranscriptPath = Join-Path $Out 'transcript-20s.json'
$script:LongTranscriptPath = Join-Path $Out 'transcript-long.json'

# =========================================================================
# step 1: material
# =========================================================================
$stepStarted = Get-Date
$materialProblems = New-Object System.Collections.Generic.List[string]
$material = [ordered]@{}

$short = Get-MediaSummary -File $ShortWav
$shortSha = Get-Sha256 -Path $ShortWav
$material.short = $short
$material.short_sha256 = $shortSha
if (-not $short.ok) { $materialProblems.Add("-ShortWav $ShortWav could not be probed") }
else {
    if ($shortSha -ne $script:ShortSha256) {
        $materialProblems.Add(("the short clip's sha256 is {0}, not {1}: the 100 ms criterion was recorded against that file" -f $shortSha, $script:ShortSha256))
    }
    if ([Math]::Abs($short.seconds - 20.0) -gt 0.001) {
        $materialProblems.Add(("the short clip is {0} s, not 20.000 +/- 0.001 s" -f (Format-Seconds $short.seconds)))
    }
    if ($short.rate -ne 16000 -or $short.channels -ne 1) {
        $materialProblems.Add(("the short clip is {0} Hz x {1}, not 16000 Hz mono" -f $short.rate, $short.channels))
    }
    $shortCodec = ($short.audio -split ',')[0]
    if ($shortCodec -ne 'pcm_s16le') {
        $materialProblems.Add(("the short clip's sound is {0}, not pcm_s16le" -f $shortCodec))
    }
}

# The long clip: the recorded one when it is there, otherwise the short clip
# tiled eight times (the same 160 s the 3.6 analysis used).
$longPath = $LongWav
if (-not (Test-Path -LiteralPath $LongWav)) {
    $script:LongSynth = $true
    $longPath = Join-Path $Out 'sample-long.wav'
    $lines = New-Object System.Collections.Generic.List[string]
    for ($copy = 0; $copy -lt 8; $copy++) {
        $lines.Add(("file '{0}'" -f ($ShortWav -replace '\\', '/')))
    }
    $listPath = Join-Path $Out 'long-tile.txt'
    Set-Content -LiteralPath $listPath -Value $lines -Encoding ASCII
    $tiled = Invoke-Process -Exe $Ffmpeg -TimeoutSec 600 -WorkingDirectory $Out -Arguments @(
        '-y', '-hide_banner', '-loglevel', 'error',
        '-f', 'concat', '-safe', '0', '-i', $listPath,
        '-c', 'copy', $longPath
    )
    if ($tiled.Exit -ne 0 -or -not (Test-Path -LiteralPath $longPath)) {
        $materialProblems.Add(("-LongWav {0} is not there and tiling it from the short clip failed (exit {1}): {2}" -f $LongWav, $tiled.Exit, (($tiled.Err, $tiled.Out) -join ' ').Trim()))
    }
}
$long = Get-MediaSummary -File $longPath
$longSha = Get-Sha256 -Path $longPath
$material.long = $long
$material.long_sha256 = $longSha
$material.long_synthesized = $script:LongSynth
if (-not $long.ok) {
    $materialProblems.Add(("the long clip {0} could not be probed" -f $longPath))
} elseif ($long.seconds -lt 120.0) {
    $materialProblems.Add(("the long clip is {0} s, and it has to be at least 120 s" -f (Format-Seconds $long.seconds)))
}

# The picture-wrapped copy of the short clip: the transcript's clock is the
# audio's, so the export has a picture and needs no offset arithmetic. Only
# libopenh264 exists in this LGPL FFmpeg build, and it wants even dimensions.
$wrapPath = Join-Path $Out 'wrap-20s.mp4'
if (Test-Path -LiteralPath $wrapPath) { Remove-Item -LiteralPath $wrapPath -Force }
$wrapped = Invoke-Process -Exe $Ffmpeg -TimeoutSec 600 -WorkingDirectory $Out -Arguments @(
    '-y', '-hide_banner', '-loglevel', 'error',
    '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=30:duration=20',
    '-i', $ShortWav, '-map', '0:v', '-map', '1:a',
    '-c:v', 'libopenh264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '96k', '-shortest',
    $wrapPath
)
$wrap = Get-MediaSummary -File $wrapPath
$material.wrap = $wrap
if ($wrapped.Exit -ne 0 -or -not $wrap.ok) {
    $materialProblems.Add(("the picture-wrapped copy could not be made (exit {0}): {1}" -f $wrapped.Exit, (($wrapped.Err, $wrapped.Out) -join ' ').Trim()))
} else {
    if ([Math]::Abs($wrap.seconds - 20.0) -gt 0.034) {
        $materialProblems.Add(("the wrapped copy is {0} s, not 20.000 +/- 0.034 s" -f (Format-Seconds $wrap.seconds)))
    }
    if ($wrap.video -notmatch '^h264,640,360,') {
        $materialProblems.Add(("the wrapped copy's picture is '{0}', not h264 640x360" -f $wrap.video))
    }
    if (-not $wrap.audio) { $materialProblems.Add('the wrapped copy has no sound stream') }
}

$materialSeconds = @{ short = [double]$short.seconds; long = [double]$long.seconds }

$stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
$materialNumbers = [ordered]@{
    short = $ShortWav
    short_sha256 = $shortSha
    short_seconds = $short.seconds
    short_rate = $short.rate
    short_channels = $short.channels
    short_audio = $short.audio
    long = $longPath
    long_synthesized = $script:LongSynth
    long_sha256 = $longSha
    long_seconds = $long.seconds
    wrap = $wrapPath
    wrap_seconds = $wrap.seconds
    wrap_video = $wrap.video
    wrap_audio = $wrap.audio
    wrap_bytes = $wrap.size
}
if ($materialProblems.Count -eq 0) {
    $detail = ("short={0}s sha256={1} 16kHz mono pcm_s16le; long={2}s sha256={3} ({4}); wrap={5}s {6} + a:0" -f
        (Format-Seconds $short.seconds), $shortSha.Substring(0, 16), (Format-Seconds $long.seconds), $longSha.Substring(0, 16),
        $(if ($script:LongSynth) { 'tiled from the short clip' } else { 'the recorded long clip' }),
        (Format-Seconds $wrap.seconds), $wrap.video)
    Write-Note ("material: short {0} is {1} B, sha256 {2}" -f (Split-Path -Leaf $ShortWav), $short.size, $shortSha)
    Write-Note ("material: long {0} is {1} B, {2} s, sha256 {3}{4}" -f $longPath, $long.size, (Format-Seconds $long.seconds), $longSha, $(if ($script:LongSynth) { ' (tiled 8x from the short clip)' } else { '' }))
    Add-Step -Name 'material' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $materialNumbers
} else {
    $detail = ($materialProblems -join '; ')
    Add-Step -Name 'material' -Status 'FAIL' -Detail $detail -Seconds $stepSeconds -Numbers $materialNumbers
    Write-Host '[NOTE] the steps after this one cannot run without material'
}
$materialOk = ($script:Steps[$script:Steps.Count - 1].status -eq 'PASS')

# =========================================================================
# step 2: transcribe
# =========================================================================
$stepStarted = Get-Date
$transcribeProblems = New-Object System.Collections.Generic.List[string]
$shortTranscript = $null
$longTranscript = $null
$transcribe = [ordered]@{}

if (-not $materialOk) {
    Add-Step -Name 'transcribe' -Status 'SKIP' -Detail 'depends on material (which did not pass)'
} else {
    # ---- the short clip: the hundred millisecond criterion lives here ----
    $started = Get-Date
    $shortRun = Invoke-Process -Exe $ZhTranscribe -TimeoutSec $TimeoutSec -WorkingDirectory $Out -Arguments @(
        '--root', $ModelRoot, '--wav', $ShortWav, '--reference', $Reference, '--json', $script:ShortTranscriptPath
    )
    $shortSeconds = ((Get-Date) - $started).TotalSeconds
    $shortLog = Join-Path $Out 'zh-transcribe-short.log'
    Set-Content -LiteralPath $shortLog -Value (($shortRun.Out, $shortRun.Err) -join "`n") -Encoding UTF8
    $transcribe.short_exit = $shortRun.Exit
    $transcribe.short_seconds = $shortSeconds

    $read = Read-JsonFile -Path $script:ShortTranscriptPath -What 'the short transcript'
    if (-not $read.Ok) { $transcribeProblems.Add($read.Why) }
    else { $shortTranscript = $read.Value }

    # The lines the criterion is read from, quoted in the report.
    $logLines = Get-Lines $shortRun.Out
    $deviation = $null
    $textLine = $null
    $fusedLine = $null
    $timingsLine = $null
    $tokensLine = $null
    foreach ($line in $logLines) {
        if ($line -match '^fused_vs_reference: (\d+) characters compared by position, (\d+) within 50 ms, worst ([0-9.]+) ms') {
            $deviation = [pscustomobject]@{
                compared = [int]$matches[1]
                inside   = [int]$matches[2]
                worst    = [double]::Parse($matches[3], [System.Globalization.CultureInfo]::InvariantCulture)
            }
        }
        elseif ($line -match '^text: (.*)$') { $textLine = $matches[1] }
        elseif ($line -match '^fused: (\d+) chars . (\d+) sentences$') {
            $fusedLine = [pscustomobject]@{ chars = [int]$matches[1]; sentences = [int]$matches[2] }
        }
        elseif ($line -match '^tokens: (\d+)$') { $tokensLine = [int]$matches[1] }
        elseif ($line -match '^# timings: cold open ([0-9.]+) s . bare SenseVoice ([0-9.]+) s . whole chain ([0-9.]+) s . hot run ([0-9.]+) s') {
            $timingsLine = [pscustomobject]@{
                cold = [double]::Parse($matches[1], [System.Globalization.CultureInfo]::InvariantCulture)
                bare = [double]::Parse($matches[2], [System.Globalization.CultureInfo]::InvariantCulture)
                chain = [double]::Parse($matches[3], [System.Globalization.CultureInfo]::InvariantCulture)
                hot = [double]::Parse($matches[4], [System.Globalization.CultureInfo]::InvariantCulture)
            }
        }
    }
    $textChars = 0
    $punctuation = 0
    $spokenChars = 0
    if ($textLine) {
        if ($textLine -match '^(.*) . (\d+) spoken chars . (\d+) punctuation') {
            $spokenChars = [int]$matches[2]
            $punctuation = [int]$matches[3]
            $textChars = @($matches[1].ToCharArray()).Count
        }
    }
    $transcribe.short = [ordered]@{
        exit    = $shortRun.Exit
        seconds = [Math]::Round($shortSeconds, 3)
        text_chars = $textChars
        spoken_chars = $spokenChars
        punctuation = $punctuation
        tokens = $tokensLine
        fused_chars = $(if ($fusedLine) { $fusedLine.chars } else { 0 })
        sentences = $(if ($fusedLine) { $fusedLine.sentences } else { 0 })
        timings = $timingsLine
        compared = $(if ($deviation) { $deviation.compared } else { 0 })
        within50 = $(if ($deviation) { $deviation.inside } else { 0 })
        worst_ms = $(if ($deviation) { $deviation.worst } else { -1 })
        transcript = $script:ShortTranscriptPath
        log     = $shortLog
    }

    if ($shortRun.Exit -ne 0) { $transcribeProblems.Add(("zh-transcribe on the short clip exited {0}" -f $shortRun.Exit)) }
    if ($null -eq $deviation) { $transcribeProblems.Add('zh-transcribe printed no fused_vs_reference line') }
    elseif ($deviation.worst -gt 100.0) {
        $transcribeProblems.Add(("the worst character is {0} ms from the reference, and the criterion is 100.0 ms" -f (Format-Number $deviation.worst '0.0')))
    }
    elseif ($null -eq $shortTranscript) {
        $transcribeProblems.Add('the short clip has no transcript file, so step 3 cannot use it')
    }

    if ($null -ne $deviation) {
        Write-Note ("transcribe: short {0} characters compared, {1} within 50 ms, worst {2} ms (criterion <= 100.0 ms)" -f $deviation.compared, $deviation.inside, (Format-Number $deviation.worst '0.0'))
    }
    if ($textLine) { Write-Note ("transcribe: text {0}" -f $textLine) }
    if ($fusedLine) { Write-Note ("transcribe: {0} chars, {1} spoken chars, {2} punctuation, {3} tokens, {4} sentences" -f $fusedLine.chars, $spokenChars, $punctuation, $tokensLine, $fusedLine.sentences) }
    if ($timingsLine) { Write-Note ("transcribe: cold open {0} s, bare SenseVoice {1} s, whole chain {2} s, hot run {3} s, wall clock {4} s" -f (Format-Number $timingsLine.cold), (Format-Number $timingsLine.bare), (Format-Number $timingsLine.chain), (Format-Number $timingsLine.hot), (Format-Seconds $shortSeconds)) }

    # ---- the long clip: no reference alignment exists for it ----
    $started = Get-Date
    $longRun = Invoke-Process -Exe $ZhTranscribe -TimeoutSec $TimeoutSec -WorkingDirectory $Out -Arguments @(
        '--root', $ModelRoot, '--wav', $longPath, '--json', $script:LongTranscriptPath
    )
    $longSeconds = ((Get-Date) - $started).TotalSeconds
    $longLog = Join-Path $Out 'zh-transcribe-long.log'
    Set-Content -LiteralPath $longLog -Value (($longRun.Out, $longRun.Err) -join "`n") -Encoding UTF8
    $longRead = Read-JsonFile -Path $script:LongTranscriptPath -What 'the long transcript'
    if ($longRead.Ok) { $longTranscript = $longRead.Value }
    $longFused = 0
    $longSentences = 0
    foreach ($line in (Get-Lines $longRun.Out)) {
        if ($line -match '^fused: (\d+) chars . (\d+) sentences$') {
            $longFused = [int]$matches[1]
            $longSentences = [int]$matches[2]
        }
    }
    $transcribe.long = [ordered]@{
        exit    = $longRun.Exit
        seconds = [Math]::Round($longSeconds, 3)
        fused_chars = $longFused
        sentences = $longSentences
        transcript = $script:LongTranscriptPath
        log     = $longLog
    }
    if ($longRun.Exit -ne 0) { $transcribeProblems.Add(("zh-transcribe on the long clip exited {0}" -f $longRun.Exit)) }
    if (-not $longRead.Ok) { $transcribeProblems.Add($longRead.Why) }
    elseif (@($longTranscript.chars).Count -eq 0) { $transcribeProblems.Add('the long clip heard no character') }
    if ($longSentences -le 0) { $transcribeProblems.Add('the long clip heard no sentence') }
    Write-Note ("transcribe: long exit {0}, {1} chars, {2} sentences, wall clock {3} s (no reference alignment exists for this clip)" -f $longRun.Exit, $longFused, $longSentences, (Format-Seconds $longSeconds))

    $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
    $transcribeNumbers = [ordered]@{
        short = $transcribe.short
        long = $transcribe.long
        criterion_ms = 100.0
        reference = $Reference
    }
    if ($transcribeProblems.Count -eq 0) {
        $detail = ("short: worst {0} ms of 100.0 ms ({1}/{2} within 50 ms), {3} chars / {4} sentences / {5} tokens, punctuation {6}, timings cold {7} s / bare {8} s / chain {9} s / hot {10} s; long: exit {11}, {12} chars / {13} sentences" -f
            (Format-Number $deviation.worst '0.0'), $deviation.inside, $deviation.compared,
            $fusedLine.chars, $fusedLine.sentences, $tokensLine, $punctuation,
            (Format-Number $timingsLine.cold), (Format-Number $timingsLine.bare), (Format-Number $timingsLine.chain), (Format-Number $timingsLine.hot),
            $longRun.Exit, $longFused, $longSentences)
        Add-Step -Name 'transcribe' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $transcribeNumbers
    } else {
        Add-Step -Name 'transcribe' -Status 'FAIL' -Detail ($transcribeProblems -join '; ') -Seconds $stepSeconds -Numbers $transcribeNumbers
        Write-LogTail -Text $shortRun.Out -Lines 10
    }
}
$transcribeOk = ($script:Steps[$script:Steps.Count - 1].status -eq 'PASS')

# =========================================================================
# steps 3..6: one API session
# =========================================================================
$session = $null
$sessionLog = ''
$candidatesOk = $false
$cutOk = $false
$exportOk = $false
$shortClip = $null
$shortProject = Join-Path $projectRoot 'e2e-short'
$longProject = Join-Path $projectRoot 'e2e-long'
$shortEnvelope = $null
$shortReport = $null
$shortAudit = $null
$longAudit = $null
$plan = $null

try {
    $session = Start-ApiSession -Exe $ConcatCli -WorkingDirectory $Out

    # ----- a project with the wrapped clip on its timeline -----
    $setupProblems = New-Object System.Collections.Generic.List[string]
    $setupProblems = $null
    if (-not $transcribeOk) {
        Add-Step -Name 'candidates' -Status 'SKIP' -Detail ("depends on transcribe (which did not pass): {0}" -f $script:Steps[$script:Steps.Count - 1].status)
    } elseif ($null -eq $shortTranscript -or $null -eq $longTranscript) {
        Add-Step -Name 'candidates' -Status 'SKIP' -Detail 'a transcript is missing, so no gap can be analysed'
    } else {
        $stepStarted = Get-Date
        $problems = New-Object System.Collections.Generic.List[string]

        if (Test-Path -LiteralPath $shortProject) { Remove-Item -LiteralPath $shortProject -Recurse -Force -ErrorAction SilentlyContinue }
        $created = Invoke-Api -Session $session -Method 'project.create' -Params ([ordered]@{
                location = $projectRoot
                name     = 'e2e-short'
                video    = [ordered]@{ width = 640; height = 360; rateNum = 30; rateDen = 1 }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $created) { $problems.Add('project.create (short): ' + (Format-ErrorReply $created)) }
        $opened = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $opened) { $problems.Add('project.open (short): ' + (Format-ErrorReply $opened)) }

        $shortSequence = ''
        if (-not (Test-ApiError $opened) -and $null -ne $opened.result.PSObject.Properties['project']) {
            $doc = $opened.result.project
            if ($null -ne $doc.PSObject.Properties['view'] -and $null -ne $doc.view.showing) { $shortSequence = "$($doc.view.showing)" }
        }
        if (-not $shortSequence) { $problems.Add('the short project came back without a timeline what is showing') }

        $imported = Invoke-Api -Session $session -Method 'media.import' -Params ([ordered]@{ path = $shortProject; file = $wrapPath }) -TimeoutMs ($TimeoutSec * 1000)
        $mediaId = ''
        if (-not (Test-ApiError $imported) -and $null -ne $imported.result -and $null -ne $imported.result.PSObject.Properties['createdId']) {
            $mediaId = "$($imported.result.createdId)"
        }
        if (-not $mediaId) { $problems.Add('media.import (wrap-20s.mp4): ' + (Format-ErrorReply $imported)) }

        $placed = $null
        if ($mediaId) {
            $placed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                    path    = $shortProject
                    command = [ordered]@{ op = 'addClipAtFirstFree'; mediaId = $mediaId; start = 0 }
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $placed -or $null -eq $placed.result -or $null -eq $placed.result.PSObject.Properties['createdId']) {
                $problems.Add('addClipAtFirstFree: ' + (Format-ErrorReply $placed))
            } else {
                $shortClip = "$($placed.result.createdId)"
            }
        }

        # The caption lane, from the transcript the candidates come from, placed
        # before the cut runs so that the cut has cues to re-time. Its own
        # failures are not this step's: the captions step reads them and says so
        # there, and the five criteria above stay what they were.
        $script:CaptionPlaced = $false
        $script:CaptionWhy = ''
        $script:CaptionSegments = @()
        $script:CaptionBefore = @()
        if (-not $shortClip) {
            $script:CaptionWhy = 'the wrapped clip is not on the timeline, so there is nothing to place captions over'
        } else {
            # No @() here: New-CaptionSegments hands back its array whole (a
            # `return ,` keeps one segment from unrolling), and wrapping that
            # again sends `segments: [[{...}]]`, which the API refuses.
            $script:CaptionSegments = New-CaptionSegments -Transcript $shortTranscript -PerCue $script:CueChars
            if ($script:CaptionSegments.Count -eq 0) {
                $script:CaptionWhy = 'the short transcript has no character to place'
            } else {
                $captionPlace = Invoke-Api -Session $session -Method 'captions.place' -Params ([ordered]@{
                        path      = $shortProject
                        clipId    = $shortClip
                        segments  = $script:CaptionSegments
                        placement = 'bottom'
                        size      = 'medium'
                    }) -TimeoutMs ($TimeoutSec * 1000)
                if (Test-ApiError $captionPlace) {
                    $script:CaptionWhy = 'captions.place on the short project: ' + (Format-ErrorReply $captionPlace)
                } else {
                    $captionRead = Get-CaptionCues -Session $session -Path $shortProject -TimeoutMs ($TimeoutSec * 1000)
                    if (-not $captionRead.Ok) {
                        $script:CaptionWhy = $captionRead.Why
                    } else {
                        $script:CaptionPlaced = $true
                        $script:CaptionBefore = @($captionRead.Cues)
                        Write-Note ("captions: {0} segment(s) of the transcript placed as {1} cue(s) over the wrapped clip, before the cut" -f
                            $script:CaptionSegments.Count, $script:CaptionBefore.Count)
                    }
                }
            }
        }

        # The envelope, measured here: the API never decodes.
        $envelopeStarted = Get-Date
        $measured = New-Envelope -File $ShortWav -Out $Out -Rate 16000
        $envelopeSeconds = ((Get-Date) - $envelopeStarted).TotalSeconds
        if (-not $measured.Ok) { $problems.Add($measured.Why) } else { $shortEnvelope = $measured.Value }
        Write-Note ("candidates: the envelope is {0} points of 10 ms RMS from FFmpeg, measured in {1} s" -f $measured.Points, (Format-Seconds $envelopeSeconds))

        if ($problems.Count -gt 0) {
            Add-Step -Name 'candidates' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds (((Get-Date) - $stepStarted).TotalSeconds)
        } else {
            $params = [ordered]@{
                path       = $shortProject
                clipId     = $shortClip
                transcript = $shortTranscript
                envelope   = $shortEnvelope
                digest     = $false
            }
            $first = Invoke-Api -Session $session -Method 'speech.candidates' -Params $params -TimeoutMs ($TimeoutSec * 1000)
            $second = Invoke-Api -Session $session -Method 'speech.candidates' -Params $params -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $first) {
                $problems.Add('speech.candidates (short): ' + (Format-ErrorReply $first))
            } elseif (Test-ApiError $second) {
                $problems.Add('speech.candidates (short, second run): ' + (Format-ErrorReply $second))
            } else {
                $shortReport = $first.result
                $audit = Measure-Candidates -Report $shortReport -Transcript $shortTranscript -MediaSeconds $materialSeconds.short
                $shortAudit = $audit

                $firstJson = ($first.result.candidates | ConvertTo-Json -Depth 20 -Compress)
                $secondJson = ($second.result.candidates | ConvertTo-Json -Depth 20 -Compress)
                $identitySame = (($first.result.identity | ConvertTo-Json -Depth 20 -Compress) -eq ($second.result.identity | ConvertTo-Json -Depth 20 -Compress))
                $same = ($firstJson -eq $secondJson) -and $identitySame

                $problems.AddRange($audit.Problems)
                if (@($audit.Candidates).Count -eq 0) { $problems.Add('no candidate: an empty list may not stand for "this clip has no gaps"') }
                if (-not $same) { $problems.Add('two identical calls answered differently (the method promises a pure function)') }
                if ($audit.Precision -lt 0.90) {
                    $problems.Add(("precision {0}: {1} of {2} gap candidates press a character" -f (Format-Number $audit.Precision), $audit.Dirty.Count, $audit.Scored))
                }
                if ($audit.Recall -lt 0.90) {
                    $problems.Add(("recall {0}: {1} of {2} holes of a candidate's length are not covered" -f (Format-Number $audit.Recall), ($audit.Eligible - $audit.Matched), $audit.Eligible))
                }

                Write-Note ("candidates: short {0} ({1}), {2} sentences, {3} chars, limits minPauseMs={4} minSilenceMs={5}" -f @($audit.Candidates).Count, (Format-Kinds $audit.Kinds), @($audit.Sentences).Count, @($audit.Chars).Count, $audit.Limits.minPauseMs, $audit.Limits.minSilenceMs)
                Write-Note ("candidates: precision {0} ({1}/{2} gap candidates press no character), recall {3} ({4}/{5} holes covered), recall by the hole's own declared kind {6}" -f (Format-Number $audit.Precision), $audit.Clean, $audit.Scored, (Format-Number $audit.Recall), $audit.Matched, $audit.Eligible, (Format-Number $audit.RecallDeclared))
                Write-Note ("candidates: the two runs are identical field by field: {0}" -f $same)
                foreach ($dirty in $audit.Dirty) { Write-Note ("candidates: precision miss: {0}" -f $dirty) }
                foreach ($miss in $audit.Misses) { Write-Note ("candidates: recall miss: {0}" -f $miss) }

                # ---- the long clip: 160 s must not blow up or time out ----
                if (Test-Path -LiteralPath $longProject) { Remove-Item -LiteralPath $longProject -Recurse -Force -ErrorAction SilentlyContinue }
                $longCreated = Invoke-Api -Session $session -Method 'project.create' -Params ([ordered]@{
                        location = $projectRoot
                        name     = 'e2e-long'
                        video    = [ordered]@{ width = 640; height = 360; rateNum = 30; rateDen = 1 }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                $longOpened = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $longProject }) -TimeoutMs ($TimeoutSec * 1000)
                $longProblems = New-Object System.Collections.Generic.List[string]
                $longSetupProblems = New-Object System.Collections.Generic.List[string]
                if (Test-ApiError $longCreated) { $longSetupProblems.Add('project.create (long): ' + (Format-ErrorReply $longCreated)) }
                if (Test-ApiError $longOpened) { $longSetupProblems.Add('project.open (long): ' + (Format-ErrorReply $longOpened)) }
                $longClip = ''
                # The long clip is an audio file, and an audio file goes on a
                # sound lane only if the project takes one; when the import or
                # the placement refuses it, the sound is wrapped in a picture the
                # way the short clip is, and the wrapped copy is used instead.
                $longFiles = New-Object System.Collections.Generic.List[string]
                $longFiles.Add($longPath)
                $longIndex = 0
                while ($longIndex -lt $longFiles.Count -and $longClip -eq '') {
                    $longFile = $longFiles[$longIndex]
                    $longIndex++
                    $longProblems.Clear()
                    $longImported = Invoke-Api -Session $session -Method 'media.import' -Params ([ordered]@{ path = $longProject; file = $longFile }) -TimeoutMs ($TimeoutSec * 1000)
                    $longMedia = ''
                    if (-not (Test-ApiError $longImported) -and $null -ne $longImported.result -and $null -ne $longImported.result.PSObject.Properties['createdId']) {
                        $longMedia = "$($longImported.result.createdId)"
                    }
                    if (-not $longMedia) {
                        $longProblems.Add(('media.import ({0}): {1}' -f (Split-Path -Leaf $longFile), (Format-ErrorReply $longImported)))
                    } else {
                        $longPlaced = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                                path    = $longProject
                                command = [ordered]@{ op = 'addClipAtFirstFree'; mediaId = $longMedia; start = 0 }
                            }) -TimeoutMs ($TimeoutSec * 1000)
                        if (Test-ApiError $longPlaced -or $null -eq $longPlaced.result.PSObject.Properties['createdId']) {
                            $longProblems.Add(('addClipAtFirstFree ({0}): {1}' -f (Split-Path -Leaf $longFile), (Format-ErrorReply $longPlaced)))
                        } else {
                            $longClip = "$($longPlaced.result.createdId)"
                            $longTimelineFile = $longFile
                        }
                    }
                    if ($longClip -eq '' -and $longIndex -ge $longFiles.Count) {
                        $longWrapPath = Join-Path $Out 'wrap-long.mp4'
                        $longWrapSeconds = [int][Math]::Ceiling($long.seconds)
                        Write-Host ("[NOTE] {0}; wrapping the long sound in a picture at {1} and trying that" -f ($longProblems -join '; '), $longWrapPath)
                        $longWrapped = Invoke-Process -Exe $Ffmpeg -TimeoutSec 1800 -WorkingDirectory $Out -Arguments @(
                            '-y', '-hide_banner', '-loglevel', 'error',
                            '-f', 'lavfi', '-i', ("testsrc2=size=640x360:rate=30:duration={0}" -f $longWrapSeconds),
                            '-i', $longPath, '-map', '0:v', '-map', '1:a',
                            '-c:v', 'libopenh264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '96k', '-shortest',
                            $longWrapPath
                        )
                        if ($longWrapped.Exit -eq 0 -and (Test-Path -LiteralPath $longWrapPath)) {
                            $longFiles.Add($longWrapPath)
                        } else {
                            $longProblems.Add(("the long sound would not go on the timeline and wrapping it failed (exit {0})" -f $longWrapped.Exit))
                        }
                    }
                }
                $longEnvelope = $null
                if ($longSetupProblems.Count -gt 0) { $problems.AddRange($longSetupProblems) }
                if ($longProblems.Count -eq 0 -and $longClip -ne '') {
                    $longMeasured = New-Envelope -File $longPath -Out $Out -Rate 16000
                    if (-not $longMeasured.Ok) { $longProblems.Add($longMeasured.Why) } else { $longEnvelope = $longMeasured.Value }
                }
                $longSeconds2 = 0.0
                $longCount = 0
                if ($longProblems.Count -eq 0) {
                    $longStarted = Get-Date
                    $longReply = Invoke-Api -Session $session -Method 'speech.candidates' -Params ([ordered]@{
                            path       = $longProject
                            clipId     = $longClip
                            transcript = $longTranscript
                            envelope   = $longEnvelope
                            digest     = $false
                        }) -TimeoutMs ($TimeoutSec * 1000)
                    $longSeconds2 = ((Get-Date) - $longStarted).TotalSeconds
                    if (Test-ApiError $longReply) {
                        $longProblems.Add('speech.candidates (long): ' + (Format-ErrorReply $longReply))
                    } else {
                        $longAudit = Measure-Candidates -Report $longReply.result -Transcript $longTranscript -MediaSeconds $materialSeconds.long
                        $longCount = @($longAudit.Candidates).Count
                        if ($longCount -eq 0) { $longProblems.Add('the long clip answered with no candidate at all') }
                        Write-Note ("candidates: long {0} ({1}) in {2} s, precision {3}, recall {4}" -f $longCount, (Format-Kinds $longAudit.Kinds), (Format-Seconds $longSeconds2), (Format-Number $longAudit.Precision), (Format-Number $longAudit.Recall))
                    }
                }
                if ($longProblems.Count -gt 0) {
                    $problems.AddRange($longProblems)
                }

                $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
                $candidateNumbers = [ordered]@{
                    short_count = @($audit.Candidates).Count
                    short_kinds = (Format-Kinds $audit.Kinds)
                    short_sentences = @($audit.Sentences).Count
                    short_chars = @($audit.Chars).Count
                    min_pause_ms = $audit.Limits.minPauseMs
                    min_silence_ms = $audit.Limits.minSilenceMs
                    precision = [Math]::Round($audit.Precision, 4)
                    recall = [Math]::Round($audit.Recall, 4)
                    recall_declared_kind = [Math]::Round($audit.RecallDeclared, 4)
                    scored = $audit.Scored
                    clean = $audit.Clean
                    eligible_holes = $audit.Eligible
                    matched_holes = $audit.Matched
                    deterministic = $same
                    envelope_points = $measured.Points
                    envelope_seconds = [Math]::Round($envelopeSeconds, 3)
                    long_count = $longCount
                    long_kinds = $(if ($longAudit) { Format-Kinds $longAudit.Kinds } else { '' })
                    long_seconds = [Math]::Round($longSeconds2, 3)
                    report = $(if ($shortReport) { ($shortReport | ConvertTo-Json -Depth 20 -Compress).Length } else { 0 })
                }
                if ($problems.Count -eq 0) {
                    $detail = ("short {0} ({1}); precision {2} recall {3}; two runs identical {4}; sentences {5}, chars {6}; long {7} ({8}) in {9} s" -f
                        @($audit.Candidates).Count, (Format-Kinds $audit.Kinds), (Format-Number $audit.Precision), (Format-Number $audit.Recall),
                        $same, @($audit.Sentences).Count, @($audit.Chars).Count, $longCount, (Format-Kinds $longAudit.Kinds), (Format-Seconds $longSeconds2))
                    Add-Step -Name 'candidates' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $candidateNumbers
                    $candidatesOk = $true
                } else {
                    Add-Step -Name 'candidates' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $candidateNumbers
                }
            }
        }
    }

    # ----- step 4: the editorial cut -----
    if (-not $candidatesOk) {
        Add-Step -Name 'cut' -Status 'SKIP' -Detail ("depends on candidates (which was {0})" -f $script:Steps[$script:Steps.Count - 1].status)
    } else {
        $stepStarted = Get-Date
        $problems = New-Object System.Collections.Generic.List[string]

        # 1. linkage off: a linked lane would be rippled as well as placed, and
        #    editorial.cut plans every lane's destination itself.
        $linkage = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                path    = $shortProject
                command = [ordered]@{ op = 'setTimelineLinkage'; timelineId = $shortSequence; on = $false }
            }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $linkage) { $problems.Add('setTimelineLinkage off: ' + (Format-ErrorReply $linkage)) }

        # 2. A history of its own for the cut. Every edit so far - import, the
        #    placement, the linkage - is a step, so `canUndo` would stay true after
        #    the cut is undone however well the batch behaved. Saving, closing and
        #    reopening keeps the document and starts an empty history, which is
        #    what makes ``canUndo == false`` mean "nothing of the cut is left"
        #    rather than "the timeline was already there".
        $freshHistory = $false
        $saved = Invoke-Api -Session $session -Method 'project.save' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
        if (Test-ApiError $saved) {
            Write-Note ('cut: project.save failed, so the history was not cleared: ' + (Format-ErrorReply $saved))
        } else {
            $closed = Invoke-Api -Session $session -Method 'project.close' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $closed) {
                Write-Note ('cut: project.close failed, so the history was not cleared: ' + (Format-ErrorReply $closed))
            } else {
                $reopenedForCut = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
                if (Test-ApiError $reopenedForCut) {
                    $problems.Add('project.open after closing (to clear the history): ' + (Format-ErrorReply $reopenedForCut))
                } else {
                    $freshHistory = -not [bool]$reopenedForCut.result.canUndo
                    Write-Note ("cut: the project was saved, closed and reopened so the cut is the only step in the history (canUndo {0}, canRedo {1}, timeline {2} s)" -f `
                        $reopenedForCut.result.canUndo, $reopenedForCut.result.canRedo, (Format-Seconds (Get-TimelineSeconds $reopenedForCut.result.project)))
                }
            }
        }

        $indices = @()
        for ($index = 0; $index -lt @($shortAudit.Candidates).Count; $index++) { $indices += $index }

        $planStarted = Get-Date
        $planned = Invoke-Api -Session $session -Method 'editorial.cut' -Params ([ordered]@{
                path       = $shortProject
                clipId     = $shortClip
                transcript = $shortTranscript
                select     = [ordered]@{ by = 'candidates'; indices = $indices }
                envelope   = $shortEnvelope
            }) -TimeoutMs ($TimeoutSec * 1000)
        $planSeconds = ((Get-Date) - $planStarted).TotalSeconds

        $usedIndices = $indices
        $indexNote = ''
        if (Test-ApiError $planned) {
            # A kind the planner refuses is dropped, named, and the reason is
            # written down: this is a report, not a quiet retry.
            $gapOnly = @()
            for ($index = 0; $index -lt @($shortAudit.Candidates).Count; $index++) {
                if (@('pause', 'silence') -contains "$($shortAudit.Candidates[$index].kind)") { $gapOnly += $index }
            }
            $why = Format-ErrorReply $planned
            Write-Note ("cut: editorial.cut refused all {0} candidates ({1}); retrying with the {2} pause/silence ones" -f $indices.Count, $why, $gapOnly.Count)
            $planned = Invoke-Api -Session $session -Method 'editorial.cut' -Params ([ordered]@{
                    path       = $shortProject
                    clipId     = $shortClip
                    transcript = $shortTranscript
                    select     = [ordered]@{ by = 'candidates'; indices = $gapOnly }
                    envelope   = $shortEnvelope
                }) -TimeoutMs ($TimeoutSec * 1000)
            $usedIndices = $gapOnly
            $indexNote = ("refused with every candidate ({0}); planned with {1} pause/silence indices instead" -f $why, $gapOnly.Count)
        }

        if (Test-ApiError $planned) {
            $problems.Add('editorial.cut: ' + (Format-ErrorReply $planned))
        } else {
            $plan = $planned.result
            $before = [double]$plan.duration.before
            $after = [double]$plan.duration.after
            $removed = [double]$plan.duration.removed
            Write-Note ("cut: the plan cuts {0} of {1} candidates, {2} -> {3} s (removed {4} s) in {5} s" -f $usedIndices.Count, $indices.Count, (Format-Seconds $before), (Format-Seconds $after), (Format-Seconds $removed), (Format-Seconds $planSeconds))
            foreach ($cut in @($plan.cuts)) {
                Write-Note ("cut: {0} - {1} s, {2} chars: {3}" -f (Format-Seconds ([double]$cut.start)), (Format-Seconds ([double]$cut.end)), ("$($cut.text)").Length, $cut.text)
            }
            foreach ($line in @($plan.summary)) { Write-Note ("cut: summary: {0}" -f $line) }
            foreach ($line in @($plan.notes)) { Write-Note ("cut: note: {0}" -f $line) }
            foreach ($lane in @($plan.lanes)) {
                Write-Note ("cut: lane {0} ({1}) removed {2}{3}" -f $lane.trackId, $lane.role, (@($lane.removed) -join ','), $(if ($lane.trimmed) { ", trimmed $($lane.trimmed)" } else { '' }))
            }
            Write-Note ("cut: {0} caption cue(s) changed, identity snapshot {1}" -f @($plan.captions).Count, $plan.identity.snapshot)

            # The batch has to survive the trip through JSON: with the default
            # -Depth of 2 its commands arrive as "System.Object[]" and
            # edit.apply refuses them.
            $commands = @($plan.batch.commands)
            if ($null -eq $plan.batch.PSObject.Properties['commands'] -or $commands.Count -eq 0) {
                $problems.Add('the plan carries no batch.commands')
            }
            foreach ($command in $commands) {
                if ($null -eq $command.PSObject.Properties['op']) {
                    $problems.Add('a batch command lost its op on the way through JSON (ConvertTo-Json -Depth)')
                    break
                }
            }

            if ($problems.Count -eq 0) {
                $applyStarted = Get-Date
                $applied = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{ path = $shortProject; command = $plan.batch }) -TimeoutMs ($TimeoutSec * 1000)
                $applySeconds = ((Get-Date) - $applyStarted).TotalSeconds
                if (Test-ApiError $applied) {
                    $problems.Add('edit.apply (the batch): ' + (Format-ErrorReply $applied))
                } else {
                    $appliedTimeline = Get-TimelineSeconds $applied.result.project
                    $canUndo = [bool]$applied.result.canUndo
                    if (-not $canUndo) { $problems.Add('edit.apply answered with canUndo false: the batch did not land as one edit') }
                    if ([Math]::Abs($appliedTimeline - $after) -gt (1.0 / 30.0)) {
                        $problems.Add(("the timeline is {0} s after the cut, and the plan said {1} s" -f (Format-Seconds $appliedTimeline), (Format-Seconds $after)))
                    }
                    Write-Note ("cut: applied {0} commands in {1} s; the timeline is {2} s, the plan said {3} s, canUndo {4}" -f $commands.Count, (Format-Seconds $applySeconds), (Format-Seconds $appliedTimeline), (Format-Seconds $after), $canUndo)

                    # One undo, and the whole cut has to go.
                    $undoStarted = Get-Date
                    $undone = Invoke-Api -Session $session -Method 'edit.undo' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
                    $undoSeconds = ((Get-Date) - $undoStarted).TotalSeconds
                    $undoTimeline = -1.0
                    $canUndoAfter = $true
                    $canRedoAfter = $false
                    if (Test-ApiError $undone) {
                        $problems.Add('edit.undo: ' + (Format-ErrorReply $undone))
                    } else {
                        $undoTimeline = Get-TimelineSeconds $undone.result.project
                        $canUndoAfter = [bool]$undone.result.canUndo
                        if ([Math]::Abs($undoTimeline - $before) -gt 0.001) {
                            $problems.Add(("one undo left the timeline at {0} s, not the {1} s it was before the cut: the batch was not one transaction" -f (Format-Seconds $undoTimeline), (Format-Seconds $before)))
                        }
                        if ($canUndoAfter) {
                            if ($freshHistory) {
                                $problems.Add('canUndo is still true after one undo: the cut was more than one step')
                            } else {
                                Write-Note 'cut: canUndo is still true after one undo, and the history was not empty (see above), so that line cannot be read as "the cut is still there"'
                            }
                        }
                        $canRedoAfter = [bool]$undone.result.canRedo
                        if (-not $canRedoAfter) { $problems.Add('canRedo is false after one undo: the undo did not step over the cut') }
                        Write-Note ("cut: one undo in {0} s took the timeline back to {1} s (before the cut it was {2} s), canUndo {3}, canRedo {4}" -f (Format-Seconds $undoSeconds), (Format-Seconds $undoTimeline), (Format-Seconds $before), $canUndoAfter, $canRedoAfter)
                    }

                    # Put the cut back for step 5: redo is the same transaction.
                    $redoStarted = Get-Date
                    $redone = Invoke-Api -Session $session -Method 'edit.redo' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
                    $redoHow = 'edit.redo'
                    $redoneTimeline = -1.0
                    if (Test-ApiError $redone) {
                        $redoHow = 'edit.apply of the same batch (edit.redo was refused: ' + (Format-ErrorReply $redone) + ')'
                        $redone = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{ path = $shortProject; command = $plan.batch }) -TimeoutMs ($TimeoutSec * 1000)
                        if (Test-ApiError $redone) { $problems.Add('putting the cut back: ' + (Format-ErrorReply $redone)) }
                        else { $redoneTimeline = Get-TimelineSeconds $redone.result.project }
                    } else {
                        $redoneTimeline = Get-TimelineSeconds $redone.result.project
                    }
                    $redoSeconds = ((Get-Date) - $redoStarted).TotalSeconds
                    if ($redoneTimeline -ge 0 -and [Math]::Abs($redoneTimeline - $after) -gt (1.0 / 30.0)) {
                        $problems.Add(("the timeline is {0} s after putting the cut back, and the plan said {1} s" -f (Format-Seconds $redoneTimeline), (Format-Seconds $after)))
                    }
                    Write-Note ("cut: the cut is back ({0}) in {1} s, the timeline is {2} s" -f $redoHow, (Format-Seconds $redoSeconds), (Format-Seconds $redoneTimeline))

                    $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
                    $cutNumbers = [ordered]@{
                        indices = $usedIndices.Count
                        indices_note = $indexNote
                        cuts = @($plan.cuts).Count
                        before = $before
                        after = $after
                        removed = $removed
                        commands = $commands.Count
                        linkage = [bool]$plan.identity.linkage
                        snapshot = $plan.identity.snapshot
                        lanes = @($plan.lanes).Count
                        captions_changed = @($plan.captions).Count
                        plan_seconds = [Math]::Round($planSeconds, 3)
                        apply_seconds = [Math]::Round($applySeconds, 3)
                        undo_seconds = [Math]::Round($undoSeconds, 3)
                        redo_seconds = [Math]::Round($redoSeconds, 3)
                        redo_how = $redoHow
                        applied_seconds = [Math]::Round($appliedTimeline, 3)
                        undone_seconds = [Math]::Round($undoTimeline, 3)
                        redone_seconds = [Math]::Round($redoneTimeline, 3)
                        can_undo_after_apply = $canUndo
                        can_undo_after_undo = $canUndoAfter
                        can_redo_after_undo = $canRedoAfter
                        history_cleared = $freshHistory
                        summary = @($plan.summary)
                    }
                    if ($problems.Count -eq 0) {
                        $detail = ("{0} candidates -> {1} cuts, {2} s -> {3} s (removed {4} s); {5} commands in one batch; canUndo true; one undo back to {6} s with canUndo {7} and canRedo {8}; put back with {9} -> {10} s" -f
                            $usedIndices.Count, @($plan.cuts).Count, (Format-Seconds $before), (Format-Seconds $after), (Format-Seconds $removed),
                            $commands.Count, (Format-Seconds $undoTimeline), $canUndoAfter, $canRedoAfter, $redoHow, (Format-Seconds $redoneTimeline))
                        Add-Step -Name 'cut' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $cutNumbers
                        $cutOk = $true
                    } else {
                        Add-Step -Name 'cut' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $cutNumbers
                    }
                }
            }
        }
        if (-not $cutOk) {
            Add-Step -Name 'cut' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds (((Get-Date) - $stepStarted).TotalSeconds)
        }
    }

    # ----- step 5: the captions, through the cut -----
    # It is measured before step 6: the export trims the timeline to -Seconds,
    # and takes cues off with the clips whose end is past the window.
    if (-not $cutOk) {
        Add-Step -Name 'captions' -Status 'SKIP' -Detail ("depends on cut (which was {0})" -f $script:Steps[$script:Steps.Count - 1].status)
    } else {
        $stepStarted = Get-Date
        $problems = New-Object System.Collections.Generic.List[string]
        $frame = 1.0 / 30.0
        $frameMs = $frame * 1000.0
        $mainCut = $null
        $charCut = $null
        $captionNumbers = [ordered]@{}

        # ---- the cut this run planned: silence, so cues move and shrink ----
        $afterCues = $null
        if (-not $script:CaptionPlaced) {
            $problems.Add('the short project has no caption lane: ' + $script:CaptionWhy)
        } else {
            $read = Get-CaptionCues -Session $session -Path $shortProject -TimeoutMs ($TimeoutSec * 1000)
            if (-not $read.Ok) { $problems.Add($read.Why) } else { $afterCues = @($read.Cues) }
        }
        if ($null -ne $afterCues) {
            $windows = Get-CutWindows -Plan $plan
            $mainCut = Measure-Captions -Transcript $shortTranscript -Before $script:CaptionBefore -After $afterCues -Windows $windows -FrameMs $frameMs -Where 'the short project, after the cut the cut step planned'
            Write-Note ("captions: short project {0} cue(s) before -> {1} cue(s) after {2} cut(s) that took {3} character(s) out ({4}); worst cue-to-speech gap {5} ms, residual {6}, overlaps {7}" -f
                $mainCut.Before, $mainCut.After, @($windows).Count, $mainCut.Deleted, $(if ($mainCut.DeletedText) { "'" + $mainCut.DeletedText + "'" } else { 'none' }),
                (Format-Number $mainCut.WorstMs '0.0'), $mainCut.Residual.Count, $mainCut.Overlaps)
            foreach ($line in $mainCut.Untraceable) { $problems.Add($line) }
            foreach ($line in $mainCut.Residual) { $problems.Add($line) }
            foreach ($line in $mainCut.Breakdown) { $problems.Add($line) }
            foreach ($line in $mainCut.OverlapPairs) { $problems.Add("two cues over one instant: $line") }
            if ($mainCut.WorstMs -gt $frameMs) {
                $problems.Add(("cue {0} is {1} ms from the speech it holds, and one frame is {2} ms" -f $mainCut.WorstCue, (Format-Number $mainCut.WorstMs '0.0'), (Format-Number $frameMs '0.0')))
            }
            # A pause cut takes no character with it, so no cue can die in it:
            # the count clause is judged on the project below, and this one is
            # written down rather than silently skipped.
            Write-Note ("captions: the short project's cut is silence, so {0} of {1} cue(s) went with it; the count clause is judged where characters are cut, below" -f ($mainCut.Before - $mainCut.After), $mainCut.Before)
        }

        # ---- the cut that takes words out ----
        # A silence cut leaves every character in its cue, so the second and
        # third clauses cannot bite there. This project gets the same captions
        # over the same wrapped clip and one cut over a run of characters: the
        # cue that said them has to be gone, and the cues either side of it have
        # to close up onto the speech they still hold.
        $charsCount = @($shortTranscript.chars).Count
        $fromChar = [Math]::Min($script:CueChars, [Math]::Max(0, $charsCount - 2))
        $toChar = [Math]::Min(($script:CueChars * 3) - 2, $charsCount)
        $captionProject = Join-Path $projectRoot 'e2e-captions'
        if ($problems.Count -eq 0 -and ($toChar - $fromChar) -lt 2) {
            $problems.Add(("the short transcript has {0} characters, too few to cut a run out of" -f $charsCount))
        } elseif ($problems.Count -eq 0) {
            if (Test-Path -LiteralPath $captionProject) { Remove-Item -LiteralPath $captionProject -Recurse -Force -ErrorAction SilentlyContinue }
            $made = Invoke-Api -Session $session -Method 'project.create' -Params ([ordered]@{
                    location = $projectRoot
                    name     = 'e2e-captions'
                    video    = [ordered]@{ width = 640; height = 360; rateNum = 30; rateDen = 1 }
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $made) { $problems.Add('project.create (captions): ' + (Format-ErrorReply $made)) }
            $openedCaption = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $captionProject }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $openedCaption) { $problems.Add('project.open (captions): ' + (Format-ErrorReply $openedCaption)) }
            $captionSequence = ''
            if ($null -ne $openedCaption -and $null -ne $openedCaption.result.PSObject.Properties['project'] -and $null -ne $openedCaption.result.project.view.showing) {
                $captionSequence = "$($openedCaption.result.project.view.showing)"
            }
            if (-not $captionSequence) { $problems.Add('the captions project came back without a timeline that is showing') }

            $captionImport = Invoke-Api -Session $session -Method 'media.import' -Params ([ordered]@{ path = $captionProject; file = $wrapPath }) -TimeoutMs ($TimeoutSec * 1000)
            $captionMedia = ''
            if (-not (Test-ApiError $captionImport) -and $null -ne $captionImport.result.PSObject.Properties['createdId']) { $captionMedia = "$($captionImport.result.createdId)" }
            if (-not $captionMedia) { $problems.Add('media.import (wrap-20s.mp4, captions project): ' + (Format-ErrorReply $captionImport)) }
            $captionClip = ''
            if ($captionMedia -and $captionSequence) {
                $captionPlaced2 = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                        path    = $captionProject
                        command = [ordered]@{ op = 'addClipAtFirstFree'; mediaId = $captionMedia; start = 0 }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                if (Test-ApiError $captionPlaced2 -or $null -eq $captionPlaced2.result.PSObject.Properties['createdId']) {
                    $problems.Add('addClipAtFirstFree (captions project): ' + (Format-ErrorReply $captionPlaced2))
                } else {
                    $captionClip = "$($captionPlaced2.result.createdId)"
                }
            }
            if ($captionClip) {
                $linkageOff = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                        path    = $captionProject
                        command = [ordered]@{ op = 'setTimelineLinkage'; timelineId = $captionSequence; on = $false }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                if (Test-ApiError $linkageOff) { $problems.Add('setTimelineLinkage off (captions project): ' + (Format-ErrorReply $linkageOff)) }
                $placedHere = Invoke-Api -Session $session -Method 'captions.place' -Params ([ordered]@{
                        path      = $captionProject
                        clipId    = $captionClip
                        segments  = $script:CaptionSegments
                        placement = 'bottom'
                        size      = 'medium'
                    }) -TimeoutMs ($TimeoutSec * 1000)
                if (Test-ApiError $placedHere) { $problems.Add('captions.place (captions project): ' + (Format-ErrorReply $placedHere)) }
                $beforeHere = Get-CaptionCues -Session $session -Path $captionProject -TimeoutMs ($TimeoutSec * 1000)
                if (-not $beforeHere.Ok) { $problems.Add($beforeHere.Why) }

                if ($problems.Count -eq 0 -and $beforeHere.Ok) {
                    $plannedChars = Invoke-Api -Session $session -Method 'editorial.cut' -Params ([ordered]@{
                            path       = $captionProject
                            clipId     = $captionClip
                            transcript = $shortTranscript
                            select     = [ordered]@{ by = 'chars'; from = $fromChar; to = $toChar }
                        }) -TimeoutMs ($TimeoutSec * 1000)
                    if (Test-ApiError $plannedChars) {
                        $problems.Add('editorial.cut by character range: ' + (Format-ErrorReply $plannedChars))
                    } else {
                        $planChars = $plannedChars.result
                        $cutText = ''
                        for ($index = $fromChar; $index -lt $toChar; $index++) { $cutText += "$($shortTranscript.chars[$index].ch)" }
                        Write-Note ("captions: the character cut takes characters {0} to {1} ('{2}'), {3} -> {4} s, {5} cue(s) changed" -f
                            $fromChar, ($toChar - 1), $cutText, $planChars.duration.before, $planChars.duration.after, @($planChars.captions).Count)
                        $appliedChars = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{ path = $captionProject; command = $planChars.batch }) -TimeoutMs ($TimeoutSec * 1000)
                        if (Test-ApiError $appliedChars) {
                            $problems.Add('edit.apply (the character cut): ' + (Format-ErrorReply $appliedChars))
                        } else {
                            $afterHere = Get-CaptionCues -Session $session -Path $captionProject -TimeoutMs ($TimeoutSec * 1000)
                            if (-not $afterHere.Ok) {
                                $problems.Add($afterHere.Why)
                            } else {
                                $charWindows = Get-CutWindows -Plan $planChars
                                $charCut = Measure-Captions -Transcript $shortTranscript -Before $beforeHere.Cues -After $afterHere.Cues -Windows $charWindows -FrameMs $frameMs -Where 'the captions project, after a cut over a run of characters'
                                Write-Note ("captions: captions project {0} cue(s) before -> {1} cue(s) after a cut of {2} character(s) ({3}); the cut's own cuts[].text says {4}; worst cue-to-speech gap {5} ms, residual {6}, overlaps {7}" -f
                                    $charCut.Before, $charCut.After, $charCut.Deleted, $(if ($charCut.DeletedText) { "'" + $charCut.DeletedText + "'" } else { 'none' }), $(($charWindows | ForEach-Object { $_.text }) -join ''),
                                    (Format-Number $charCut.WorstMs '0.0'), $charCut.Residual.Count, $charCut.Overlaps)
                                foreach ($line in $charCut.Untraceable) { $problems.Add($line) }
                                foreach ($line in $charCut.Residual) { $problems.Add($line) }
                                foreach ($line in $charCut.Breakdown) { $problems.Add($line) }
                                foreach ($line in $charCut.OverlapPairs) { $problems.Add("two cues over one instant: $line") }
                                if ($charCut.WorstMs -gt $frameMs) {
                                    $problems.Add(("cue {0} is {1} ms from the speech it holds, and one frame is {2} ms" -f $charCut.WorstCue, (Format-Number $charCut.WorstMs '0.0'), (Format-Number $frameMs '0.0')))
                                }
                                if ($charCut.Deleted -le 0) {
                                    $problems.Add('the character cut took no character out, so it cannot judge the cues it was made for')
                                }
                                if ($charCut.After -ge $charCut.Before) {
                                    $problems.Add(("{0} cue(s) before the character cut and {1} after: a cue that said only cut characters has to go" -f $charCut.Before, $charCut.After))
                                }
                                if ($charCut.Residual.Count -gt 0) {
                                    $problems.Add(("{0} character(s) the cut took out are still in a cue" -f $charCut.Residual.Count))
                                }
                            }
                        }

                        # ---- the reverse self-check, off unless asked for ----
                        if ($BreakCaptions -and $problems.Count -eq 0 -and $null -ne $charCut) {
                            $ordered = @($afterHere.Cues | Sort-Object { [double]$_.start })
                            $target = $(if ($ordered.Count -gt 0) { $ordered[$ordered.Count - 1] } else { $null })
                            if ($null -eq $target) {
                                $problems.Add('the reverse self-check has no cue to shave')
                            } else {
                                Write-Note ("captions: -BreakCaptions shortens cue {0} {1:F3}-{2:F3} s by {3} ms and the step has to fail" -f
                                    $target.id, [double]$target.start, [double]$target.end, (Format-Number ($script:BreakSeconds * 1000.0) '0'))
                                $shaved = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                                        path    = $captionProject
                                        command = [ordered]@{ op = 'trimClip'; clipId = "$($target.id)"; edge = 'end'; delta = (-1.0 * $script:BreakSeconds); ripple = $false }
                                    }) -TimeoutMs ($TimeoutSec * 1000)
                                if (Test-ApiError $shaved) {
                                    $problems.Add('the reverse self-check could not shorten the cue: ' + (Format-ErrorReply $shaved))
                                } else {
                                    $reread = Get-CaptionCues -Session $session -Path $captionProject -TimeoutMs ($TimeoutSec * 1000)
                                    if (-not $reread.Ok) {
                                        $problems.Add($reread.Why)
                                    } else {
                                        $broken = Measure-Captions -Transcript $shortTranscript -Before $beforeHere.Cues -After $reread.Cues -Windows $charWindows -FrameMs $frameMs -Where 'the reverse self-check'
                                        if ($broken.WorstMs -le $frameMs) {
                                            $problems.Add(("the reverse self-check did not bite: cue {0} was shortened by {1} ms and still covers its speech to {2} ms" -f
                                                    $target.id, (Format-Number ($script:BreakSeconds * 1000.0) '0'), (Format-Number $broken.WorstMs '0.0')))
                                        } else {
                                            $problems.Add(("the reverse self-check -BreakCaptions shortened cue {0} by {1} ms, and cue {2} no longer holds its speech: {3} ms past the cue, one frame is {4} ms" -f
                                                    $target.id, (Format-Number ($script:BreakSeconds * 1000.0) '0'), $broken.WorstCue, (Format-Number $broken.WorstMs '0.0'), (Format-Number $frameMs '0.0')))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            $closedCaption = Invoke-Api -Session $session -Method 'project.close' -Params ([ordered]@{ path = $captionProject }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $closedCaption) { Write-Note ('captions: project.close (captions project) said ' + (Format-ErrorReply $closedCaption)) }
        }

        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
        $captionNumbers = [ordered]@{
            short_before = $(if ($mainCut) { $mainCut.Before } else { 0 })
            short_after = $(if ($mainCut) { $mainCut.After } else { 0 })
            short_cuts = $(if ($plan) { @($plan.cuts).Count } else { 0 })
            short_deleted_chars = $(if ($mainCut) { $mainCut.Deleted } else { 0 })
            short_worst_ms = $(if ($mainCut) { [Math]::Round($mainCut.WorstMs, 3) } else { -1 })
            short_worst_cue = $(if ($mainCut) { $mainCut.WorstCue } else { '' })
            short_residual = $(if ($mainCut) { $mainCut.Residual.Count } else { -1 })
            short_overlaps = $(if ($mainCut) { $mainCut.Overlaps } else { -1 })
            chars_from = $fromChar
            chars_to = $toChar
            cut_before = $(if ($charCut) { $charCut.Before } else { 0 })
            cut_after = $(if ($charCut) { $charCut.After } else { 0 })
            cut_deleted_chars = $(if ($charCut) { $charCut.Deleted } else { 0 })
            cut_deleted_text = $(if ($charCut) { $charCut.DeletedText } else { '' })
            cut_worst_ms = $(if ($charCut) { [Math]::Round($charCut.WorstMs, 3) } else { -1 })
            cut_worst_cue = $(if ($charCut) { $charCut.WorstCue } else { '' })
            cut_residual = $(if ($charCut) { $charCut.Residual.Count } else { -1 })
            cut_overlaps = $(if ($charCut) { $charCut.Overlaps } else { -1 })
            cues = $script:CueChars
            tolerance_ms = [Math]::Round($frameMs, 3)
            frame = $frame
            self_check = [bool]$BreakCaptions
            project = $captionProject
        }
        if ($problems.Count -eq 0) {
            $detail = ("short {0}->{1} cue(s) across {2} silence cut(s), worst {3} ms of {4} ms; a cut of characters {5}-{6}: {7}->{8} cue(s), worst {9} ms, deleted characters absent {10}, overlaps {11}" -f
                $mainCut.Before, $mainCut.After, $captionNumbers.short_cuts, (Format-Number $mainCut.WorstMs '0.0'), (Format-Number $frameMs '0.0'),
                $fromChar, ($toChar - 1), $charCut.Before, $charCut.After, (Format-Number $charCut.WorstMs '0.0'),
                $(if ($charCut.Residual.Count -eq 0) { 'in every cue' } else { 'NOT' }), $charCut.Overlaps)
            Add-Step -Name 'captions' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $captionNumbers
        } else {
            Add-Step -Name 'captions' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $captionNumbers
        }
    }

    # ----- step 6: export the first Seconds of the cut timeline -----
    if (-not $cutOk) {
        Add-Step -Name 'export' -Status 'SKIP' -Detail ("depends on cut (which was {0})" -f $script:Steps[$script:Steps.Count - 1].status)
    } else {
        $stepStarted = Get-Date
        $problems = New-Object System.Collections.Generic.List[string]

        # Trim the timeline to exactly -Seconds. The delta is in seconds and goes
        # the other way (right is positive), so it is negative here. The cut leaves
        # twelve clips on the picture lane, so the tail comes off one clip at a
        # time: the clip whose end is furthest along is trimmed back to the instant
        # -Seconds falls on, and a clip that ends entirely beyond it is taken out
        # whole - trimming it to nothing is not a thing a clip can do.
        #
        # A trim that comes off short is not the end of the loop. Trimming the clip
        # whose end is furthest can uncover a shorter clip that was already past
        # -Seconds - a caption cue the cut re-timed no longer follows the picture it
        # was placed over, so shortening that picture does not take the cue with it.
        # The next pass then finds the cue, and a clip that gives up nothing at all
        # is taken out whole.
        $trimAttempts = 0
        $removals = 0
        # How the tail actually came off, counted so that the evidence can tell a
        # single trim from a run of them, and a whole clip taken out from a trim:
        # a tail that needed several passes must not look like a tail that came
        # off in one, and a clip taken out because a trim gave up nothing must
        # not pass silently as a trim.
        $shortTrims = 0
        $overhangRemovals = 0
        $stuckRemovals = 0
        $timeline = 0.0
        $trimmed = $null
        for ($attempt = 0; $attempt -lt 40; $attempt++) {
            $document = $null
            if ($null -ne $trimmed -and -not (Test-ApiError $trimmed) -and $null -ne $trimmed.result.PSObject.Properties['project']) {
                $document = $trimmed.result.project
            } else {
                $view = Invoke-Api -Session $session -Method 'project.get' -Params ([ordered]@{ path = $shortProject }) -TimeoutMs ($TimeoutSec * 1000)
                if (-not (Test-ApiError $view) -and $null -ne $view.result -and $null -ne $view.result.PSObject.Properties['project']) {
                    $document = $view.result.project
                } else {
                    $problems.Add('the timeline could not be read back: ' + (Format-ErrorReply $view))
                    break
                }
            }
            $timeline = Get-TimelineSeconds $document
            $over = $timeline - $Seconds
            if ([Math]::Abs($over) -le 0.001) { break }
            if ($over -lt 0) {
                $problems.Add(("the timeline is {0} s, shorter than the {1}.000 s asked for, and a trim cannot lengthen it" -f (Format-Seconds $timeline), $Seconds))
                break
            }
            $last = Get-LastClip $document
            if ($null -eq $last) { $problems.Add('the timeline has no clip to trim'); break }
            if ($over -ge ($last.len - 0.000001)) {
                $trimmed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                        path    = $shortProject
                        command = [ordered]@{ op = 'removeClips'; clipIds = @($last.id); ripple = $false }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                $removals++
                $overhangRemovals++
                if (Test-ApiError $trimmed) { $problems.Add('removeClips: ' + (Format-ErrorReply $trimmed)); break }
                if (($timeline - (Get-TimelineSeconds $trimmed.result.project)) -lt 0.000001) {
                    $problems.Add(("taking clip {0} out changed nothing" -f $last.id))
                    break
                }
                continue
            }
            $delta = [Math]::Round(-$over, 6)
            $trimmed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                    path    = $shortProject
                    command = [ordered]@{ op = 'trimClip'; clipId = $last.id; edge = 'end'; delta = $delta; ripple = $false }
                }) -TimeoutMs ($TimeoutSec * 1000)
            $trimAttempts++
            if (Test-ApiError $trimmed) { $problems.Add('trimClip: ' + (Format-ErrorReply $trimmed)); break }
            $shrank = $timeline - (Get-TimelineSeconds $trimmed.result.project)
            if ($shrank -lt ($over - 0.001)) {
                # Less came off the timeline than came off the clip: another clip
                # still ends further along, and the next pass has its name.
                $shortTrims++
                Write-Note ("export: trimming {0} (lane {1}) by {2} s moved the timeline by {3} s, because a clip that ends further along holds it" -f
                    $last.id, $last.lane, (Format-Seconds $over), (Format-Seconds $shrank))
                if ($shrank -gt 0.001) { continue }
                # A clip that gives up nothing at all is not trimmed below one
                # frame, so it comes out whole instead.
                $removed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                        path    = $shortProject
                        command = [ordered]@{ op = 'removeClips'; clipIds = @($last.id); ripple = $false }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                $removals++
                $stuckRemovals++
                if (Test-ApiError $removed) { $problems.Add('removeClips: ' + (Format-ErrorReply $removed)); break }
                $trimmed = $removed
                continue
            }
        }
        # Which of the three routes the tail came off by, in words, so that a
        # reader of the log can tell them apart without re-reading the counters.
        if ($trimAttempts -eq 1 -and $shortTrims -eq 0 -and $removals -eq 0) {
            $route = 'once: 1 trimClip, no removal'
        } elseif ($trimAttempts -eq 0 -and $removals -gt 0) {
            $route = ("whole-clip removal only: 0 trimClip, {0} removeClips ({1} for ending past the window, {2} because the trim gave up nothing)" -f
                $removals, $overhangRemovals, $stuckRemovals)
        } else {
            $route = ("repeated: {0} trimClip ({1} of them short), {2} removeClips ({3} for ending past the window, {4} because the trim gave up nothing)" -f
                $trimAttempts, $shortTrims, $removals, $overhangRemovals, $stuckRemovals)
        }
        Write-Note ("export: the tail came off {0}; the timeline is {1} s after {2} edit.apply call(s)" -f
            $route, (Format-Seconds $timeline), ($trimAttempts + $removals))
        if ($null -ne $trimmed -and -not (Test-ApiError $trimmed)) {
            $timeline = Get-TimelineSeconds $trimmed.result.project
        }
        if ($problems.Count -eq 0 -and [Math]::Abs($timeline - $Seconds) -gt 0.001) {
            $problems.Add(("the timeline is {0} s after trimming, not {1}.000 s" -f (Format-Seconds $timeline), $Seconds))
        }

        $settings = $(if ($null -ne $trimmed -and $null -ne $trimmed.result.PSObject.Properties['settings']) { $trimmed.result.settings } else { $null })
        $width = $(if ($settings) { [int]$settings.width } else { 640 })
        $height = $(if ($settings) { [int]$settings.height } else { 360 })
        $rateNum = $(if ($settings) { [int]$settings.rateNum } else { 30 })
        $rateDen = $(if ($settings) { [int]$settings.rateDen } else { 1 })
        $frame = $rateDen / $rateNum

        $exportPath = Join-Path $Out 'e2e-10s.mp4'
        if ($problems.Count -eq 0) {
            if (Test-Path -LiteralPath $exportPath) { Remove-Item -LiteralPath $exportPath -Force }
            $exportStarted = Get-Date
            $run = Invoke-Api -Session $session -Method 'export.run' -Params ([ordered]@{
                    path   = $shortProject
                    output = $exportPath
                    crf    = 28
                    preset = 'veryfast'
                }) -TimeoutMs ($TimeoutSec * 1000)
            if (Test-ApiError $run) {
                $problems.Add('export.run: ' + (Format-ErrorReply $run))
            } else {
                $job = "$($run.result.job)"
                $waited = Wait-Job -Session $session -Job $job
                $exportSeconds = ((Get-Date) - $exportStarted).TotalSeconds
                if ($waited.Kind -eq 'timeout') {
                    $detail = ("job {0} did not end within {1} s" -f $job, $TimeoutSec)
                    if ($null -ne $waited.Last) { $detail = $detail + (" (last export.progress: frame {0}/{1}, stage {2})" -f $waited.Last.frame, $waited.Last.total, $waited.Last.stage) }
                    $problems.Add($detail)
                } elseif ($waited.Kind -eq 'failed') {
                    $problems.Add('export.failed: ' + (Format-ErrorReply ([pscustomobject]@{ error = $waited.Event.params.error })))
                } else {
                    $done = $waited.Event.params
                    if (-not (Test-Path -LiteralPath $exportPath)) {
                        $problems.Add("$exportPath does not exist after export.done")
                    } else {
                        $bytes = (Get-Item -LiteralPath $exportPath).Length
                        $sha = Get-Sha256 -Path $exportPath
                        $probe = Get-MediaSummary -File $exportPath
                        if ($bytes -le 102400) { $problems.Add(("the file is {0} B, not over 102400 B" -f $bytes)) }
                        if ($probe.seconds -lt ($Seconds - $frame) -or $probe.seconds -gt ($Seconds + $frame)) {
                            $problems.Add(("ffprobe says {0} s, outside {1} +/- 1 frame ({2})" -f (Format-Seconds $probe.seconds), $Seconds, (Format-Seconds $frame)))
                        }
                        if ($probe.codec -ne 'h264') { $problems.Add(("the codec is {0}, not h264" -f $probe.codec)) }
                        if ($probe.pix_fmt -ne 'yuv420p') { $problems.Add(("the pixel format is {0}, not yuv420p" -f $probe.pix_fmt)) }
                        if ($probe.width -ne $width -or $probe.height -ne $height) {
                            $problems.Add(("the picture is {0}x{1}, and the timeline is {2}x{3}" -f $probe.width, $probe.height, $width, $height))
                        }
                        if ([int]$done.width -ne $width -or [int]$done.height -ne $height) {
                            $problems.Add(("export.done says {0}x{1}, and the timeline is {2}x{3}" -f $done.width, $done.height, $width, $height))
                        }
                        Write-Note ("export: {0} B, sha256 {1}" -f $bytes, $sha)
                        Write-Note ("export: ffprobe says {0} s, {1}x{2}, {3}, {4}; export.done says {5}x{6}" -f (Format-Seconds $probe.seconds), $probe.width, $probe.height, $probe.codec, $probe.pix_fmt, $done.width, $done.height)
                        Write-Note ("export: {0} frames reported, {1} s of wall clock from export.run to export.done" -f $waited.Frames, (Format-Seconds $exportSeconds))

                        $stepSeconds = ((Get-Date) - $stepStarted).TotalSeconds
                        $exportNumbers = [ordered]@{
                            path = $exportPath
                            bytes = $bytes
                            sha256 = $sha
                            seconds = $probe.seconds
                            width = $probe.width
                            height = $probe.height
                            codec = $probe.codec
                            pix_fmt = $probe.pix_fmt
                            done_width = [int]$done.width
                            done_height = [int]$done.height
                            frames = $waited.Frames
                            export_seconds = [Math]::Round($exportSeconds, 3)
                            trims = $trimAttempts
                            short_trims = $shortTrims
                            removals = $removals
                            removals_overhang = $overhangRemovals
                            removals_stuck = $stuckRemovals
                            tail_route = $route
                            timeline_after_trim = $timeline
                            crf = 28
                            preset = 'veryfast'
                        }
                        if ($problems.Count -eq 0) {
                            $detail = ("{0} B, sha256 {1}; {2} s +/- 1 frame, {3}x{4} {5} {6}; {7} frames in {8} s; tail route {9}" -f
                                $bytes, $sha.Substring(0, 16), (Format-Seconds $probe.seconds), $probe.width, $probe.height,
                                $probe.codec, $probe.pix_fmt, $waited.Frames, (Format-Seconds $exportSeconds), $route)
                            Add-Step -Name 'export' -Status 'PASS' -Detail $detail -Seconds $stepSeconds -Numbers $exportNumbers
                            $exportOk = $true
                        } else {
                            Add-Step -Name 'export' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds $stepSeconds -Numbers $exportNumbers
                        }
                    }
                }
            }
        }
        if (-not $exportOk) {
            Add-Step -Name 'export' -Status 'FAIL' -Detail ($problems -join '; ') -Seconds (((Get-Date) - $stepStarted).TotalSeconds)
        }
    }
} catch {
    $exception = $_.Exception.Message
    Write-Host "[ERROR] exception: $exception"
    $have = @($script:Steps | ForEach-Object { $_.name })
    foreach ($name in @('candidates', 'cut', 'captions', 'export')) {
        if ($have -notcontains $name) {
            Add-Step -Name $name -Status 'FAIL' -Detail ("exception in the API session: $exception")
        }
    }
} finally {
    if ($null -ne $session) {
        $ended = Stop-ApiSession -Session $session
        $sessionLog = $ended.Log
        $script:Meta['session_exit'] = $ended.Exit
        $logPath = Join-Path $Out 'engine.log'
        Set-Content -LiteralPath $logPath -Value $sessionLog -Encoding UTF8
        if ($ended.Exit -ne 0) { Write-Host ("[LOG] the CLI exited {0}" -f $ended.Exit); Write-LogTail -Text $sessionLog }
    }
}

# =========================================================================
# result
# =========================================================================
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
    stated  = $stated
    skipped = $skips.Count
    seconds = [Math]::Round($script:RunSeconds, 3)
    exit_code = $exitCode
    meta    = $script:Meta
    steps   = $script:Steps
    notes   = $script:Notes
}
$document | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $Json -Encoding UTF8
Write-Host ("json: {0}" -f $Json)

exit $exitCode
