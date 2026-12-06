#Requires -Version 5.1
<#
.SYNOPSIS
    The Chinese speech four-step smoke test, on Windows, against a development build.

.DESCRIPTION
    Drives four steps of the workflow a Chinese voice-over goes through, through
    the Concat API on stdin (`concat-cli api`), and judges each one:

      1. open       create a temporary project, then open it, and prove it is
                    open: a second process must be refused the folder
      2. setup      import the media, place it, trim the timeline to 10 s
      3. transcribe hear the clip (`captions.transcribe`) - a capability probe
      4. silence    the gap/pause/breath candidates (`speech.candidates`), from
                    a transcript and an envelope this script assembles
      5. export     render the 10 s timeline and measure the file

    Each step prints one line:

      [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value>

    and the last line is `[RESULT] stated=PASS|FAIL skipped=N`. A step that the
    build cannot do yet is SKIP, never a silent pass: SKIP is counted in the
    RESULT line and makes the exit code 2.

    Exit codes: 0 every step passed; 1 at least one FAIL; 2 nothing failed but
    something was skipped (a capability that has not landed).

    See docs/windows-zh-smoke.md for the criteria of each step, why step 3
    skips on today's build, where step 4's two inputs come from, and the
    Windows traps this machine has already hit.

.PARAMETER ConcatCli
    The CLI binary that speaks the API on stdin. Default: src\target\quick\concat-cli.exe.

.PARAMETER Concat
    The window binary, only reported on (name and size). Default:
    src\target\quick\concat.exe.

.PARAMETER Media
    The clip to transcribe and export. Default: empty, and a 15 s test source is
    generated with ffmpeg in -Out. Needs to be at least -Seconds + 0.5 s long.

.PARAMETER ProjectDir
    The project folder to create. Default: <-Out>\project\zh-smoke.

.PARAMETER Out
    Where every intermediate file lands, kept at the end and printed. Default:
    %TEMP%\concat-zh-smoke-<yyyyMMdd-HHmmss>.

.PARAMETER Ffmpeg
    Default: D:\concat-deps\ffmpeg\bin\ffmpeg.exe (used to make the test source).

.PARAMETER Ffprobe
    Default: D:\concat-deps\ffmpeg\bin\ffprobe.exe (used to measure the export).

.PARAMETER TranscribeMethod
    The API method that hears a clip. Default: captions.transcribe.

.PARAMETER SilenceMethod
    The API method that reports the gap/silence/breath candidates. Default:
    speech.candidates, the method 3.5 delivered.

.PARAMETER TranscriptFile
    A transcript to analyse, already in the API's `transcript` shape:
    {"timing": "fuse"|"coarse", "source": "...", "chars": [{"ch",
    "startMs", "endMs"}]}. Written by `vedit-speech`'s `zh-transcribe
    --json`. When absent, `-ZhTranscribe` and `-ModelRoot` make one, and
    failing both, step 3's own segments are spread over each character.

.PARAMETER EnvelopeFile
    An energy envelope to analyse, already in the API's `envelope` shape:
    {"source", "rateHz", "windowMs", "hopMs", "points": [{"atMs",
    "db"}]}. When absent it is measured with FFmpeg from `-Media`.

.PARAMETER EnvelopeRate
    The rate the envelope is measured at, in hertz. Default: 16000, the rate
    the models hear; the envelope is only ever measured on the caller's side.

.PARAMETER ZhTranscribe
    `vedit-speech`'s `zh-transcribe` example, which makes a transcript for
    step 4 when neither -TranscriptFile nor step 3 has one. Default: empty.

.PARAMETER ModelRoot
    The speech bundle `zh-transcribe` opens. Default: empty.

.PARAMETER Language
    The language handed to the transcribe call. Default: zh.

.PARAMETER Seconds
    The length of the timeline to export, and what the export is judged
    against (9.5-10.5 s). Default: 10.

.PARAMETER Width
    Output width of the project. Default: 1280.

.PARAMETER Height
    Output height of the project. Default: 720.

.PARAMETER TimeoutSec
    How long one wait may take - a call's reply, or the export's events.
    Default: 600.

.PARAMETER PrependFfmpegBin
    Put D:\concat-deps\ffmpeg\bin on PATH when it is not there. Off by default:
    a missing entry is reported as an error, because the program would otherwise
    die at launch with 0xC0000135 before reaching main.

.PARAMETER Help
    Print this usage and stop.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1 -Help

.EXAMPLE
    . D:\concat-deps\build-env.ps1
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1

.EXAMPLE
    scripts\windows-zh-smoke.ps1 -Media D:\clips\zh-intro.mp4 -Out D:\smoke\zh -Seconds 10
#>
[CmdletBinding()]
param(
    [string] $ConcatCli = '',
    [string] $Concat = '',
    [string] $Media = '',
    [string] $ProjectDir = '',
    [string] $Out = '',
    [string] $Ffmpeg = '',
    [string] $Ffprobe = '',
    [string] $TranscribeMethod = 'captions.transcribe',
    [string] $SilenceMethod = 'speech.candidates',
    [string] $TranscriptFile = '',
    [string] $EnvelopeFile = '',
    [int] $EnvelopeRate = 16000,
    [string] $ZhTranscribe = '',
    [string] $ModelRoot = '',
    [string] $Language = 'zh',
    [int] $Seconds = 10,
    [int] $Width = 1280,
    [int] $Height = 720,
    [int] $TimeoutSec = 600,
    [switch] $PrependFfmpegBin,
    [switch] $Help
)

# A native command's stderr is not an exception here: every command's output is
# read and judged explicitly.
$ErrorActionPreference = 'Continue'

# concat-doc's tick: 705,600,000 to the second, in every project file.
$script:Ticks = 705600000
$script:FfmpegBin = 'D:\concat-deps\ffmpeg\bin'

function Show-Usage {
    Write-Host @'
windows-zh-smoke.ps1 - the Chinese speech four-step smoke test, on Windows

  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-zh-smoke.ps1 [-Options]

  -ConcatCli <path>       default: <repo>\src\target\quick\concat-cli.exe
  -Concat <path>          default: <repo>\src\target\quick\concat.exe
  -Media <path>           default: none; a 15 s test source is made in -Out
  -ProjectDir <path>      default: <-Out>\project\zh-smoke
  -Out <dir>              default: %TEMP%\concat-zh-smoke-<yyyyMMdd-HHmmss>
  -Ffmpeg <path>          default: D:\concat-deps\ffmpeg\bin\ffmpeg.exe
  -Ffprobe <path>         default: D:\concat-deps\ffmpeg\bin\ffprobe.exe
  -TranscribeMethod <m>   default: captions.transcribe
  -SilenceMethod <m>      default: speech.candidates
  -TranscriptFile <path>  a transcript for step 4, in the API's `transcript` shape
  -EnvelopeFile <path>    an envelope for step 4, in the API's `envelope` shape
  -EnvelopeRate <hz>      default: 16000 (measured here, never by the API)
  -ZhTranscribe <path>    the example that makes a transcript when none is given
  -ModelRoot <dir>        the speech bundle it opens
  -Language <code>        default: zh
  -Seconds <n>            default: 10 (the timeline, judged 9.5-10.5 s)
  -Width <px>             default: 1280
  -Height <px>            default: 720
  -TimeoutSec <n>         default: 600 (one wait)
  -PrependFfmpegBin       add D:\concat-deps\ffmpeg\bin to PATH when absent
  -Help                   this text

  Each step prints [STEP] <name> <PASS|FAIL|SKIP> <criterion and measured value>;
  the last line is [RESULT] stated=PASS|FAIL skipped=N.
  Exit codes: 0 all passed, 1 a FAIL, 2 nothing failed but a step was skipped.
'@
}

function Write-Fail {
    param([string] $Message)
    Write-Host "[ERROR] $Message"
}

# ----- step bookkeeping -----------------------------------------------------

$script:Results = New-Object System.Collections.Generic.List[object]

function Add-Step {
    param(
        [string] $Name,
        [string] $Status,
        [string] $Detail
    )
    $script:Results.Add([pscustomobject]@{ Name = $Name; Status = $Status; Detail = $Detail })
    Write-Host ("[STEP] {0} {1} {2}" -f $Name, $Status, $Detail)
    switch ($Name) {
        'transcribe' { $script:TranscribeStatus = $Status }
        'setup' { $script:SetupStatus = $Status }
    }
}

# ----- native commands ------------------------------------------------------

# Runs a program and returns its exit code and both streams as text. Nothing is
# thrown: PowerShell 5.1 turns a native command's stderr into a
# NativeCommandError record, and a smoke run has to read it, not die of it.
function Invoke-Native {
    param(
        [string] $Exe,
        [string[]] $Arguments
    )
    $out = & $Exe @Arguments 2>&1 | ForEach-Object { "$_" }
    return [pscustomobject]@{
        Exit = $LASTEXITCODE
        Out  = (@($out) -join "`n")
    }
}

# The API's reply to a call, and a running list of every event seen meanwhile.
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

# Reads one line of the session's stdout, or $null when the wait ran out or the
# process closed its output.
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
# code page, and a Chinese path in -ProjectDir would arrive mangled).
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
    $json = $call | ConvertTo-Json -Depth 12 -Compress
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
            if ($message.method -eq $Progress) { $last = $message.params; continue }
            if ($message.params -and $message.params.job -eq $Job) {
                if ($message.method -eq $Done) { return [pscustomobject]@{ Kind = 'done'; Event = $message; Last = $last } }
                if ($message.method -eq $Failed) { return [pscustomobject]@{ Kind = 'failed'; Event = $message; Last = $last } }
            }
        }
        [void]$Session.Events.Add($message)
    }
    return [pscustomobject]@{ Kind = 'timeout'; Event = $null; Last = $last }
}

# Ends the session: closes stdin (the CLI waits for its jobs and then exits) and
# returns its exit code and engine log.
function Stop-ApiSession {
    param($Session, [int] $TimeoutMs = 60000)
    try { $Session.Process.StandardInput.Close() } catch { }
    if (-not $Session.Process.WaitForExit($TimeoutMs)) {
        try { $Session.Process.Kill() } catch { }
        return [pscustomobject]@{ Exit = -1; Log = 'the process had to be killed'; Killed = $true }
    }
    $log = ''
    if ($Session.Errors.Wait(5000)) { $log = $Session.Errors.Result }
    return [pscustomobject]@{ Exit = $Session.Process.ExitCode; Log = $log; Killed = $false }
}

# An API error object says whether the build knows the method at all: a name the
# request enum does not have comes back as serde's "unknown variant `x`, expected
# one of ...", which is a capability that has not landed, not a failure.
function Test-MethodAbsent {
    param($Reply, [string] $Method)
    if ($null -eq $Reply) { return $false }
    if ($null -eq $Reply.PSObject.Properties['error']) { return $false }
    $error = $Reply.error
    $code = ''
    if ($error.PSObject.Properties['data'] -and $error.data.PSObject.Properties['code']) { $code = "$($error.data.code)" }
    $message = "$($error.message)"
    if ($message -match 'unknown variant' -and $message.Contains($Method)) { return $true }
    if ($code -eq 'invalid' -and $message -match 'unknown variant') { return $true }
    return $false
}

function Format-ErrorReply {
    param($Reply)
    if ($null -eq $Reply) { return 'no reply' }
    if ($null -eq $Reply.PSObject.Properties['error']) { return 'no error' }
    $code = ''
    if ($Reply.error.PSObject.Properties['data'] -and $Reply.error.data.PSObject.Properties['code']) { $code = "$($Reply.error.data.code)" }
    return ("$code " + "$($Reply.error.message)").Trim()
}

# The last lines of an engine log, for a step that failed.
function Write-LogTail {
    param([string] $Text, [int] $Lines = 8)
    if ([string]::IsNullOrWhiteSpace($Text)) { Write-Host '[LOG] (the engine log was empty)'; return }
    $kept = @($Text -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 } | Select-Object -Last $Lines)
    foreach ($line in $kept) { Write-Host "[LOG] $line" }
}

# The timeline's length in seconds, from the project document a reply carries.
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

# A transcript's characters spread over the segments a transcription heard:
# each segment's text is dealt out across its own span, which is what the API
# calls coarse timing. Its own fallback, so step 4 needs no model of its own
# when step 3 already heard the clip.
function ConvertTo-CoarseTranscript {
    param($Segments, [string] $Source)
    $chars = New-Object System.Collections.Generic.List[object]
    foreach ($segment in $Segments) {
        $text = "$($segment.text)"
        $letters = @($text.ToCharArray() | Where-Object { -not [char]::IsWhiteSpace($_) })
        if ($letters.Count -eq 0) { continue }
        $start = [double]$segment.start * 1000.0
        $width = ([double]$segment.end * 1000.0 - $start) / $letters.Count
        for ($i = 0; $i -lt $letters.Count; $i++) {
            $chars.Add([ordered]@{
                    ch      = [string]$letters[$i]
                    startMs = [Math]::Round($start + $width * $i, 3)
                    endMs   = [Math]::Round($start + $width * ($i + 1), 3)
                })
        }
    }
    return [ordered]@{ timing = 'coarse'; source = $Source; chars = $chars }
}

# The envelope the request takes, measured from `File` with FFmpeg: mono at
# `Rate`, 10 ms blocks, the RMS of each in dBFS. The API does not measure this -
# it is handed over - so the measurement lives here, on the caller's side, and
# the reply echoes the `source` line back as the identity of what was measured.
#
# FFmpeg prints `-inf` for a window of digital silence; it is written as
# vedit-audio's own floor (-120 dBFS) so every point is a finite level.
function New-Envelope {
    param([string] $Ffmpeg, [string] $File, [string] $Out, [int] $Rate)
    $stats = Join-Path $Out 'astats.txt'
    if (Test-Path -LiteralPath $stats) { Remove-Item -LiteralPath $stats -Force }
    $samples = [int]($Rate / 100)
    $chain = "aresample=$Rate,asetnsamples=n=$samples`:p=0,astats=metadata=1`:reset=1,ametadata=mode=print`:key=lavfi.astats.Overall.RMS_level`:file=astats.txt"
    Push-Location $Out
    try {
        $made = Invoke-Native -Exe $Ffmpeg -Arguments @(
            '-v', 'error', '-nostdin', '-i', $File, '-map', '0:a:0', '-af', $chain, '-f', 'null', '-'
        )
    } finally {
        Pop-Location
    }
    if ($made.Exit -ne 0 -or -not (Test-Path -LiteralPath $stats)) {
        return [pscustomobject]@{
            Ok    = $false
            Why   = ("ffmpeg could not measure {0} (exit {1}): {2}" -f $File, $made.Exit, $made.Out)
            Value = $null
        }
    }
    $points = New-Object System.Collections.Generic.List[object]
    $at = $null
    $culture = [System.Globalization.CultureInfo]::InvariantCulture
    foreach ($line in (Get-Content -LiteralPath $stats)) {
        if ($line -match 'pts_time:\s*([0-9]+(?:\.[0-9]+)?)') {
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
        return [pscustomobject]@{ Ok = $false; Why = "$File has no sound to measure"; Value = $null }
    }
    return [pscustomobject]@{
        Ok    = $true
        Why   = ''
        Value = [ordered]@{
            source   = "ffmpeg astats: $chain"
            rateHz   = $Rate
            windowMs = [Math]::Round(1000.0 / 100.0, 3)
            hopMs    = [Math]::Round(1000.0 / 100.0, 3)
            points   = $points
        }
    }
}

# Reads a JSON file a person handed in, or says which one would not read.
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

function Format-Seconds {
    param([double] $Value)
    return $Value.ToString('0.000', [System.Globalization.CultureInfo]::InvariantCulture)
}

# ----- usage and preflight --------------------------------------------------

if ($Help) {
    Show-Usage
    exit 0
}

$repo = Split-Path -Parent $PSScriptRoot
if (-not $ConcatCli) { $ConcatCli = Join-Path $repo 'src\target\quick\concat-cli.exe' }
if (-not $Concat) { $Concat = Join-Path $repo 'src\target\quick\concat.exe' }
if (-not $Ffmpeg) { $Ffmpeg = Join-Path $script:FfmpegBin 'ffmpeg.exe' }
if (-not $Ffprobe) { $Ffprobe = Join-Path $script:FfmpegBin 'ffprobe.exe' }
if (-not $Out) { $Out = Join-Path $env:TEMP ('concat-zh-smoke-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
if (-not $ProjectDir) { $ProjectDir = Join-Path $Out 'project\zh-smoke' }

Write-Host 'windows-zh-smoke: the Chinese speech four-step smoke test'
Write-Host ("  concat-cli : {0}" -f $ConcatCli)

# The FFmpeg DLLs are not beside a development build's exe: without this folder
# on PATH the program never reaches main (STATUS_DLL_NOT_FOUND, 0xC0000135).
$onPath = @($env:PATH -split ';' | Where-Object { $_.Trim().TrimEnd('\') -ieq $script:FfmpegBin })
if ($onPath.Count -eq 0) {
    if ($PrependFfmpegBin) {
        $env:PATH = $script:FfmpegBin + ';' + $env:PATH
        Write-Host ("  PATH       : prepended {0}" -f $script:FfmpegBin)
    } else {
        Write-Fail ("{0} is not on PATH. The development build finds its FFmpeg DLLs there and nowhere else, and without it the program exits with 0xC0000135 before main. Dot-source D:\concat-deps\build-env.ps1 first, or pass -PrependFfmpegBin." -f $script:FfmpegBin)
        exit 1
    }
}
Write-Host ("  out        : {0}" -f $Out)
Write-Host ''

if (-not (Test-Path -LiteralPath $ConcatCli)) {
    Write-Fail ("{0} is not there. Build it: . D:\concat-deps\build-env.ps1; cargo build --profile quick -p concat-cli (in src\)" -f $ConcatCli)
    exit 1
}
if (-not (Test-Path -LiteralPath $Ffmpeg) -or -not (Test-Path -LiteralPath $Ffprobe)) {
    Write-Fail ("ffmpeg and ffprobe are needed from {0} (generating the test source and measuring the export)" -f $script:FfmpegBin)
    exit 1
}
if (Test-Path -LiteralPath $Concat) {
    $window = Get-Item -LiteralPath $Concat
    Write-Host ("  window     : {0} ({1:N0} bytes)" -f $Concat, $window.Length)
} else {
    Write-Host ("  window     : {0} (not built; not needed by this smoke test)" -f $Concat)
}

New-Item -ItemType Directory -Force -Path $Out | Out-Null

# One test source, when none was handed in: 15 s of a picture and a tone, small
# enough to keep, made locally - nothing is downloaded. See the doc for why
# these codecs: the FFmpeg build here is LGPL, so there is no libx264.
if (-not $Media) {
    $Media = Join-Path $Out 'zh-smoke-source.mp4'
    Write-Host ("  media      : generating {0}" -f $Media)
    $made = Invoke-Native -Exe $Ffmpeg -Arguments @(
        '-y', '-hide_banner', '-loglevel', 'error',
        '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=30:duration=15',
        '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=15',
        '-c:v', 'libopenh264', '-pix_fmt', 'yuv420p',
        '-c:a', 'aac', '-b:a', '96k', '-shortest',
        $Media
    )
    if ($made.Exit -ne 0 -or -not (Test-Path -LiteralPath $Media)) {
        Write-Fail ("ffmpeg could not make the test source (exit {0}): {1}" -f $made.Exit, $made.Out)
        exit 1
    }
} elseif (-not (Test-Path -LiteralPath $Media)) {
    Write-Fail ("-Media {0} is not there" -f $Media)
    exit 1
}
$mediaItem = Get-Item -LiteralPath $Media
Write-Host ("  media      : {0} ({1:N0} bytes)" -f $Media, $mediaItem.Length)
Write-Host ("  project    : {0}" -f $ProjectDir)
Write-Host ''

$script:TranscribeStatus = 'SKIP'
$script:SetupStatus = 'SKIP'
$mediaSeconds = 0.0
$clipId = ''

# ----- step 1: open --------------------------------------------------------
#
# In a session of its own, so the exit code and the engine log are this step's.
$script:OpenStatus = 'FAIL'
try {
    if (Test-Path -LiteralPath $ProjectDir) {
        Remove-Item -LiteralPath $ProjectDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    $parent = Split-Path -Parent $ProjectDir
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    $name = Split-Path -Leaf $ProjectDir

    $open = Start-ApiSession -Exe $ConcatCli -WorkingDirectory $Out
    $created = Invoke-Api -Session $open -Method 'project.create' -Params ([ordered]@{
            location = $parent
            name     = $name
            video    = [ordered]@{ width = $Width; height = $Height; rateNum = 30; rateDen = 1 }
        }) -TimeoutMs ($TimeoutSec * 1000)
    if ($null -eq $created) {
        Add-Step 'open' 'FAIL' 'project.create: no reply'
    } elseif ($null -ne $created.PSObject.Properties['error']) {
        Add-Step 'open' 'FAIL' ("project.create: " + (Format-ErrorReply $created))
    } else {
        $opened = Invoke-Api -Session $open -Method 'project.open' -Params ([ordered]@{ path = $ProjectDir }) -TimeoutMs ($TimeoutSec * 1000)
        # The real signal that the engine has the project open, rather than that
        # a call said so: the folder is locked while it is open, so a second
        # process is refused and names the holder. A log line reading "opened"
        # is what this would rather assert - 0.2.13 writes none, see
        # docs/windows-zh-smoke.md - and a lock is the stronger of the two,
        # because it is enforced rather than reported.
        $holder = ''
        $second = Start-ApiSession -Exe $ConcatCli -WorkingDirectory $Out
        try {
            $again = Invoke-Api -Session $second -Method 'project.open' -Params ([ordered]@{ path = $ProjectDir }) -TimeoutMs ($TimeoutSec * 1000)
            if ($null -eq $again) { $holder = 'the second process gave no reply' }
            elseif ($null -eq $again.PSObject.Properties['error']) { $holder = 'a second process opened the same project at once' }
            else { $holder = Format-ErrorReply $again }
        } finally {
            Stop-ApiSession -Session $second | Out-Null
        }
        $ended = Stop-ApiSession -Session $open
        $file = Join-Path $ProjectDir 'concat.json'

        $sequence = ''
        $problems = New-Object System.Collections.Generic.List[string]
        if ($null -eq $opened) { $problems.Add('project.open: no reply') }
        elseif ($null -ne $opened.PSObject.Properties['error']) { $problems.Add('project.open: ' + (Format-ErrorReply $opened)) }
        else {
            $result = $opened.result
            $project = $null
            if ($null -ne $result -and $null -ne $result.PSObject.Properties['project']) { $project = $result.project }
            if ($null -eq $project) { $problems.Add('result.project is null') }
            else {
                if ($null -ne $project.PSObject.Properties['sequences']) {
                    $sequence = (@($project.sequences.PSObject.Properties.Name) -join ',')
                }
                if (-not $sequence) { $problems.Add('result.project carries no sequence') }
            }
        }
        if ($null -eq $opened -and $ended.Killed) { $problems.Add('the CLI had to be killed') }
        if ($ended.Exit -ne 0) { $problems.Add("the CLI exited $($ended.Exit)") }
        if (-not (Test-Path -LiteralPath $file)) { $problems.Add("$file was not written") }
        # The engine log: 0.2.13 logs its build and machine on start-up and
        # nothing about a project it adopts, so the criterion here is that it
        # says nothing *against* this project - no WARN or ERROR naming it.
        $logLines = @($ended.Log -split "`r?`n" | Where-Object { $_.Trim().Length -gt 0 })
        $complaints = @($logLines | Where-Object { $_ -match '\b(WARN|ERROR)\b' -and $_.Contains($ProjectDir) })
        if ($complaints.Count -gt 0) { $problems.Add(("the engine log warns about this project: " + $complaints[0])) }

        if (-not ($holder -match 'is open in')) {
            $problems.Add(("a second process was not refused the project, so nothing proved it open: " + $holder))
        }

        if ($problems.Count -eq 0) {
            $script:OpenStatus = 'PASS'
            $size = (Get-Item -LiteralPath $file).Length
            $logNote = 'no WARN/ERROR naming it'
            Add-Step 'open' 'PASS' ("project={0} sequences={1} concat.json={2}B exit={3} log={4} lines, {5}; a second process was refused it" -f (Split-Path -Leaf $ProjectDir), $sequence, $size, $ended.Exit, $logLines.Count, $logNote)
        } else {
            Add-Step 'open' 'FAIL' ($problems -join '; ')
            Write-LogTail -Text $ended.Log
        }
    }
} catch {
    Add-Step 'open' 'FAIL' ("exception: " + $_.Exception.Message)
}

# ----- steps 2..5: one session --------------------------------------------

$session = $null
$engineLog = ''
$exitCode = 0
try {
    $session = Start-ApiSession -Exe $ConcatCli -WorkingDirectory $Out

    $reopened = $null
    if ($script:OpenStatus -eq 'PASS') {
        $reopened = Invoke-Api -Session $session -Method 'project.open' -Params ([ordered]@{ path = $ProjectDir }) -TimeoutMs ($TimeoutSec * 1000)
    }

    # ----- step 2: setup (import, place, trim to -Seconds) -----
    $setupDetail = ''
    if ($script:OpenStatus -ne 'PASS') {
        Add-Step 'setup' 'SKIP' 'depends on open (which did not pass)'
    } elseif ($null -eq $reopened -or $null -ne $reopened.PSObject.Properties['error']) {
        Add-Step 'setup' 'FAIL' ('project.open in the working session: ' + (Format-ErrorReply $reopened))
    } else {
        $probe = Invoke-Api -Session $session -Method 'media.probe' -Params ([ordered]@{ path = $Media }) -TimeoutMs ($TimeoutSec * 1000)
        if ($null -eq $probe -or $null -ne $probe.PSObject.Properties['error']) {
            Add-Step 'setup' 'FAIL' ('media.probe: ' + (Format-ErrorReply $probe))
        } else {
            if ($null -ne $probe.result.PSObject.Properties['duration']) { $mediaSeconds = [double]$probe.result.duration }
            $imported = Invoke-Api -Session $session -Method 'media.import' -Params ([ordered]@{ path = $ProjectDir; file = $Media }) -TimeoutMs ($TimeoutSec * 1000)
            $importedId = ''
            if ($null -ne $imported -and $null -ne $imported.PSObject.Properties['result'] -and $null -ne $imported.result.PSObject.Properties['createdId']) {
                $importedId = "$($imported.result.createdId)"
            }
            if (-not $importedId) {
                Add-Step 'setup' 'FAIL' ('media.import: ' + (Format-ErrorReply $imported))
            } elseif ($mediaSeconds -lt ($Seconds + 0.5)) {
                Add-Step 'setup' 'FAIL' ("the media is $(Format-Seconds $mediaSeconds) s long; the export is judged at 9.5-10.5 s, so it needs at least $($Seconds + 0.5) s")
            } else {
                $placed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                        path    = $ProjectDir
                        command = [ordered]@{ op = 'addClipAtFirstFree'; mediaId = $importedId; start = 0 }
                    }) -TimeoutMs ($TimeoutSec * 1000)
                if ($null -ne $placed -and $null -ne $placed.PSObject.Properties['result'] -and $null -ne $placed.result.PSObject.Properties['createdId']) {
                    $clipId = "$($placed.result.createdId)"
                }
                if (-not $clipId) { Add-Step 'setup' 'FAIL' ('addClipAtFirstFree: ' + (Format-ErrorReply $placed)) }
                else {
                    # The timeline is what gets exported: cut it to -Seconds.
                    $trimmed = $placed
                    if ($mediaSeconds -gt ($Seconds + 0.05)) {
                        $trimmed = Invoke-Api -Session $session -Method 'edit.apply' -Params ([ordered]@{
                                path    = $ProjectDir
                                command = [ordered]@{
                                    op     = 'trimClip'
                                    clipId = $clipId
                                    edge   = 'end'
                                    delta  = [Math]::Round($(0 - ($mediaSeconds - $Seconds)), 3)
                                }
                            }) -TimeoutMs ($TimeoutSec * 1000)
                    }
                    $timeline = 0.0
                    if ($null -ne $trimmed -and $null -ne $trimmed.PSObject.Properties['result']) {
                        $timeline = Get-TimelineSeconds $trimmed.result.project
                    }
                    if ([Math]::Abs($timeline - $Seconds) -gt 0.05) {
                        Add-Step 'setup' 'FAIL' ("the timeline is $(Format-Seconds $timeline) s after trimming, not $(Format-Seconds $Seconds) s: " + (Format-ErrorReply $trimmed))
                    } else {
                        Add-Step 'setup' 'PASS' ("media=$(Format-Seconds $mediaSeconds)s id=$importedId clip=$clipId timeline=$(Format-Seconds $timeline)s")
                    }
                }
            }
        }
    }

    # ----- step 3: transcribe (a capability probe) -----
    $segments = @()
    if ($script:SetupStatus -ne 'PASS') {
        Add-Step 'transcribe' 'SKIP' ("depends on setup (which was $($script:SetupStatus))")
    } else {
        $models = Invoke-Api -Session $session -Method 'models.list' -Params $null -TimeoutMs ($TimeoutSec * 1000)
        $known = @()
        $ready = @()
        if ($null -ne $models -and $null -ne $models.PSObject.Properties['result'] -and $null -ne $models.result.PSObject.Properties['transcribers']) {
            $known = @($models.result.transcribers)
            $ready = @($known | Where-Object { $_.downloaded -eq $true })
        }
        if ($ready.Count -eq 0) {
            # A capability, not a failure: the model a Chinese transcription needs
            # is not on this machine and this run downloads nothing.
            Add-Step 'transcribe' 'SKIP' ("no transcriber model is downloaded (models.list: $($known.Count) known, 0 downloaded); 3.4's zh chain lives in vedit-speech and is not what captions.transcribe runs, and this run downloads nothing")
        } else {
            $model = @($ready | Where-Object { $_.englishOnly -ne $true })[0]
            if ($null -eq $model) { $model = $ready[0] }
            $started = Invoke-Api -Session $session -Method $TranscribeMethod -Params ([ordered]@{
                    path     = $ProjectDir
                    clipId   = $clipId
                    model    = "$($model.id)"
                    language = $Language
                }) -TimeoutMs ($TimeoutSec * 1000)
            if ($null -eq $started) {
                Add-Step 'transcribe' 'FAIL' ("$TranscribeMethod gave no reply")
            } elseif (Test-MethodAbsent -Reply $started -Method $TranscribeMethod) {
                Add-Step 'transcribe' 'SKIP' ("the build has no $TranscribeMethod (unknown variant); 3.4 not delivered")
            } elseif ($null -ne $started.PSObject.Properties['error']) {
                Add-Step 'transcribe' 'FAIL' ("${TranscribeMethod}: " + (Format-ErrorReply $started))
            } else {
                $job = "$($started.result.job)"
                $waited = Wait-Job -Session $session -Job $job -Done 'captions.done' -Failed 'captions.failed' -Progress 'captions.progress'
                if ($waited.Kind -eq 'timeout') {
                    $detail = "job $job never ended within $TimeoutSec s"
                    if ($null -ne $waited.Last) { $detail = $detail + (" (last stage {0}, {1})" -f $waited.Last.stage, $waited.Last.fraction) }
                    Add-Step 'transcribe' 'FAIL' $detail
                } elseif ($waited.Kind -eq 'failed') {
                    $why = Format-ErrorReply ([pscustomobject]@{ error = $waited.Event.params.error })
                    if ($why -match 'not downloaded|no model') {
                        Add-Step 'transcribe' 'SKIP' ("the model is not on this machine ($why); 3.4's zh backend is not shipped yet")
                    } else {
                        Add-Step 'transcribe' 'FAIL' ("captions.failed: $why")
                    }
                } else {
                    $segments = @($waited.Event.params.segments)
                    $bad = @($segments | Where-Object {
                            $null -eq $_.PSObject.Properties['start'] -or $null -eq $_.PSObject.Properties['end'] -or
                            [double]$_.end -le [double]$_.start
                        })
                    if ($segments.Count -eq 0) {
                        Add-Step 'transcribe' 'FAIL' "captions.done carried no segment (nothing was heard)"
                    } elseif ($bad.Count -gt 0) {
                        Add-Step 'transcribe' 'FAIL' ("$($bad.Count) of $($segments.Count) segments has no timestamp, or end <= start")
                    } else {
                        $first = $segments[0]
                        Add-Step 'transcribe' 'PASS' ("model=$($model.id) language=$Language segments=$($segments.Count) first=$(Format-Seconds ([double]$first.start))s-$(Format-Seconds ([double]$first.end))s, every end > start")
                    }
                }
            }
        }
    }

    # ----- step 4: the gap, pause and breath candidates -----
    #
    # `speech.candidates` is a pure function of two inputs - the character-timed
    # transcript, and the energy envelope when something measured the sound - so
    # this step assembles both on the caller's side and hands them over. The API
    # measures neither: the transcript is 3.4's chain, from a file a run wrote or
    # from `zh-transcribe` itself, and the envelope is FFmpeg's own RMS. That is
    # the method's shape rather than a shortcut in this script; see
    # docs/windows-zh-smoke.md.
    $silenceWhy = ''
    $transcript = $null
    $howTranscript = ''
    if ($script:SetupStatus -ne 'PASS') {
        $silenceWhy = "depends on setup (which was $($script:SetupStatus))"
    } elseif ($TranscriptFile) {
        $read = Read-JsonFile -Path $TranscriptFile -What 'the transcript'
        if (-not $read.Ok) { $silenceWhy = $read.Why }
        elseif ($null -eq $read.Value.PSObject.Properties['chars']) { $silenceWhy = "$TranscriptFile carries no chars" }
        else { $transcript = $read.Value; $howTranscript = "file $TranscriptFile" }
    } elseif ($ZhTranscribe -and $ModelRoot) {
        $made = Join-Path $Out 'transcript.json'
        if (Test-Path -LiteralPath $made) { Remove-Item -LiteralPath $made -Force }
        $run = Invoke-Native -Exe $ZhTranscribe -Arguments @('--root', $ModelRoot, '--wav', $Media, '--json', $made)
        if ($run.Exit -ne 0 -or -not (Test-Path -LiteralPath $made)) {
            $silenceWhy = ("zh-transcribe could not make a transcript (exit {0}): {1}" -f $run.Exit, $run.Out)
        } else {
            $read = Read-JsonFile -Path $made -What 'the transcript'
            if ($read.Ok) {
                $transcript = $read.Value
                $howTranscript = "zh-transcribe on $(Split-Path -Leaf $Media)"
            } else { $silenceWhy = $read.Why }
        }
    } elseif ($segments.Count -gt 0) {
        $transcript = ConvertTo-CoarseTranscript -Segments $segments -Source "captions.transcribe on $(Split-Path -Leaf $Media)"
        $howTranscript = 'step 3 segments, coarse'
    } else {
        $silenceWhy = 'no transcript: no -TranscriptFile, no -ZhTranscribe/-ModelRoot pair, and step 3 heard nothing'
    }

    $envelope = $null
    $howEnvelope = ''
    if (-not $silenceWhy) {
        if ($EnvelopeFile) {
            $read = Read-JsonFile -Path $EnvelopeFile -What 'the envelope'
            if (-not $read.Ok) { $silenceWhy = $read.Why }
            elseif ($null -eq $read.Value.PSObject.Properties['points']) { $silenceWhy = "$EnvelopeFile carries no points" }
            else { $envelope = $read.Value; $howEnvelope = "file $EnvelopeFile" }
        } else {
            $measured = New-Envelope -Ffmpeg $Ffmpeg -File $Media -Out $Out -Rate $EnvelopeRate
            if ($measured.Ok) { $envelope = $measured.Value; $howEnvelope = 'ffmpeg astats, measured here' }
            else { $howEnvelope = 'none - ' + $measured.Why }
        }
    }

    if ($silenceWhy) {
        Add-Step 'silence' 'SKIP' $silenceWhy
    } else {
        $params = [ordered]@{
            path       = $ProjectDir
            clipId     = $clipId
            transcript = $transcript
            digest     = $false
        }
        if ($null -ne $envelope) { $params['envelope'] = $envelope }
        $reply = Invoke-Api -Session $session -Method $SilenceMethod -Params $params -TimeoutMs ($TimeoutSec * 1000)
        if ($null -eq $reply) {
            Add-Step 'silence' 'FAIL' ("$SilenceMethod gave no reply")
        } elseif (Test-MethodAbsent -Reply $reply -Method $SilenceMethod) {
            Add-Step 'silence' 'SKIP' ("the build has no $SilenceMethod (unknown variant)")
        } elseif ($null -ne $reply.PSObject.Properties['error']) {
            Add-Step 'silence' 'FAIL' ("${SilenceMethod}: " + (Format-ErrorReply $reply))
        } else {
            $report = $reply.result
            $list = @()
            $sentences = @()
            if ($null -ne $report -and $null -ne $report.PSObject.Properties['candidates']) { $list = @($report.candidates) }
            if ($null -ne $report -and $null -ne $report.identity -and $null -ne $report.identity.PSObject.Properties['sentences']) {
                $sentences = @($report.identity.sentences)
            }
            $problems = New-Object System.Collections.Generic.List[string]
            if ($null -eq $report) { $problems.Add('the reply carries no result') }
            if ($list.Count -eq 0) { $problems.Add('no candidate: an empty list may not stand for "this clip has no gaps"') }
            if ($list.Count -gt 0 -and $sentences.Count -eq 0) { $problems.Add('no sentence spans in the identity, so "not across a sentence" cannot be audited') }
            $kinds = @{}
            foreach ($candidate in $list) {
                $kind = "$($candidate.kind)"
                $kinds[$kind] = 1 + [int]($kinds[$kind])
                if (@('pause', 'silence', 'breath') -notcontains $kind) {
                    $problems.Add("kind '$kind' is not one of the three")
                    continue
                }
                $from = [double]$candidate.source.startMs
                $to = [double]$candidate.source.endMs
                if ($to -le $from) { $problems.Add("$kind $from-$to ms does not last") }
                if ($to -gt ($mediaSeconds * 1000.0 + 50.0)) { $problems.Add("$kind reaches past the media") }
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
                    # The invariant the method promises: a candidate covers a
                    # stretch of at most one sentence, so no candidate crosses a
                    # sentence boundary.
                    $covered = 0
                    foreach ($sentence in $sentences) {
                        $overlap = [Math]::Min($to, [double]$sentence.endMs) - [Math]::Max($from, [double]$sentence.startMs)
                        if ($overlap -gt 0.001) { $covered++ }
                    }
                    if ($covered -gt 1) { $problems.Add("$kind $from-$to ms covers the spoken time of $covered sentences") }
                }
            }
            $summary = (($kinds.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ')
            if ($problems.Count -gt 0) {
                Add-Step 'silence' 'FAIL' ((@($problems | Select-Object -First 4)) -join '; ')
            } else {
                $first = $list[0]
                $detail = "candidates={0} ({1}), transcript={2}, envelope={3}; first {4} {5}-{6} ms suggests {7}-{8}; every candidate lasts, stays inside the media, and covers at most one sentence" -f `
                    $list.Count, $summary, $howTranscript, $howEnvelope, $first.kind, `
                    ([Math]::Round([double]$first.source.startMs, 1)), ([Math]::Round([double]$first.source.endMs, 1)), `
                    ([Math]::Round([double]$first.suggested.startMs, 1)), ([Math]::Round([double]$first.suggested.endMs, 1))
                Add-Step 'silence' 'PASS' $detail
            }
        }
    }

    # ----- step 5: export 10 s -----
    if ($script:SetupStatus -ne 'PASS') {
        Add-Step 'export' 'SKIP' ("depends on setup (which was $($script:SetupStatus))")
    } else {
        $output = Join-Path $Out ('zh-smoke-' + $Seconds + 's.mp4')
        if (Test-Path -LiteralPath $output) { Remove-Item -LiteralPath $output -Force }
        $run = Invoke-Api -Session $session -Method 'export.run' -Params ([ordered]@{
                path   = $ProjectDir
                output = $output
                crf    = 28
                preset = 'veryfast'
            }) -TimeoutMs ($TimeoutSec * 1000)
        if ($null -eq $run -or $null -ne $run.PSObject.Properties['error']) {
            Add-Step 'export' 'FAIL' ('export.run: ' + (Format-ErrorReply $run))
        } else {
            $job = "$($run.result.job)"
            $waited = Wait-Job -Session $session -Job $job
            if ($waited.Kind -eq 'timeout') {
                $detail = "job $job did not end within $TimeoutSec s"
                if ($null -ne $waited.Last) { $detail = $detail + (" (last export.progress: frame {0}/{1}, stage {2})" -f $waited.Last.frame, $waited.Last.total, $waited.Last.stage) }
                Add-Step 'export' 'FAIL' $detail
            } elseif ($waited.Kind -eq 'failed') {
                Add-Step 'export' 'FAIL' ('export.failed: ' + (Format-ErrorReply ([pscustomobject]@{ error = $waited.Event.params.error })))
            } else {
                $problems = New-Object System.Collections.Generic.List[string]
                $notes = New-Object System.Collections.Generic.List[string]
                $done = $waited.Event.params
                $notes.Add(("export.done says {0}x{1}" -f $done.width, $done.height))
                # (a) the file, and its size
                if (-not (Test-Path -LiteralPath $output)) {
                    $problems.Add("$output does not exist after export.done")
                } else {
                    $bytes = (Get-Item -LiteralPath $output).Length
                    if ($bytes -le 102400) { $problems.Add("the file is $bytes B, not over 102400 B") }
                    else { $notes.Add("file=$bytes B > 102400 B") }
                }
                # (b) the length, read by ffprobe
                if (Test-Path -LiteralPath $Ffprobe) {
                    $measured = Invoke-Native -Exe $Ffprobe -Arguments @(
                        '-v', 'error', '-show_entries', 'format=duration',
                        '-of', 'default=noprint_wrappers=1:nokey=1', $output
                    )
                    $duration = 0.0
                    $readable = [double]::TryParse(($measured.Out.Trim() -split "`n")[0], [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$duration)
                    if ($measured.Exit -ne 0 -or -not $readable) {
                        $problems.Add("ffprobe could not read a duration: $($measured.Out.Trim())")
                    } elseif ($duration -lt 9.5 -or $duration -gt 10.5) {
                        $problems.Add("ffprobe says $(Format-Seconds $duration) s, outside 9.5-10.5 s")
                    } else {
                        $notes.Add("duration=$(Format-Seconds $duration)s in 9.5-10.5 s")
                    }
                    # (c) the stream, printed rather than asserted
                    $stream = Invoke-Native -Exe $Ffprobe -Arguments @(
                        '-v', 'error', '-select_streams', 'v:0', '-show_entries',
                        'stream=codec_name,width,height,pix_fmt', '-of', 'csv=p=0', $output
                    )
                    if ($stream.Exit -eq 0 -and $stream.Out.Trim()) {
                        $notes.Add("stream=$($stream.Out.Trim())")
                    } else {
                        $notes.Add('stream=(ffprobe read no video stream)')
                    }
                } else {
                    $problems.Add("$Ffprobe is not there, so the length could not be measured")
                }

                if ($problems.Count -eq 0) {
                    Add-Step 'export' 'PASS' ($notes -join '; ')
                } else {
                    Add-Step 'export' 'FAIL' (($problems + $notes) -join '; ')
                }
            }
        }
    }
} catch {
    Write-Fail ("unexpected exception: " + $_.Exception.Message)
    if (@($script:Results | Where-Object { $_.Name -eq 'setup' }).Count -eq 0) {
        Add-Step 'setup' 'FAIL' ('exception: ' + $_.Exception.Message)
    }
} finally {
    if ($null -ne $session) {
        $ended = Stop-ApiSession -Session $session
        $engineLog = $ended.Log
        if ($ended.Exit -ne 0) {
            Write-Host ("[LOG] the CLI exited {0} (a non-zero exit is a failure of the run, not of a step)" -f $ended.Exit)
        }
    }
}

# ----- the result line -----------------------------------------------------

$failed = @($script:Results | Where-Object { $_.Status -eq 'FAIL' })
$skipped = @($script:Results | Where-Object { $_.Status -eq 'SKIP' })
$stated = 'PASS'
if ($failed.Count -gt 0) { $stated = 'FAIL' }

if ($stated -eq 'FAIL') {
    Write-Host ''
    Write-Host 'The engine log, last lines:'
    Write-LogTail -Text $engineLog -Lines 12
}

Write-Host ''
Write-Host ("kept: {0}" -f $Out)
Write-Host ("[RESULT] stated={0} skipped={1}" -f $stated, $skipped.Count)

if ($failed.Count -gt 0) { exit 1 }
if ($skipped.Count -gt 0) { exit 2 }
exit 0
