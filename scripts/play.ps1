# Windows process manager for a single local expedition.
[CmdletBinding()]
param(
    [ValidateSet('Start','Status','Stop','Next')][string]$Action = 'Start',
    [ValidatePattern('^[a-zA-Z0-9_-]{1,96}$')][string]$World = 'isles-01',
    [ValidateRange(1,8)][int]$Count = 4,
    [ValidateRange(1,65535)][int]$Port = 7878,
    [switch]$Workshop,
    [switch]$Relay,
    [switch]$Lineage,
    [switch]$Growth,
    [ValidateRange(2,2147483647)][int]$Generation,
    [string]$Limits
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$mode = 'play'
if (@($Relay,$Workshop,$Lineage,$Growth).Where({ $_ }).Count -gt 1) { throw 'Choose only one preset.' }
if ($Action -eq 'Next' -and (!($Lineage -or $Growth) -or !$PSBoundParameters.ContainsKey('Generation'))) {
    throw 'Use Next with -Lineage or -Growth and specify -Generation N.'
}
if ($Action -ne 'Next' -and $PSBoundParameters.ContainsKey('Generation')) { throw 'Generation requires Next.' }
if ($Growth) {
    $mode = 'growth'
    if (!$PSBoundParameters.ContainsKey('World')) { $World = 'growth-01' }
    if (!$PSBoundParameters.ContainsKey('Port')) { $Port = 7890 }
}
if ($Lineage) {
    $mode = 'lineage'
    if (!$PSBoundParameters.ContainsKey('World')) { $World = 'lineage-01' }
    if (!$PSBoundParameters.ContainsKey('Port')) { $Port = 7888 }
}
if ($Relay) {
    $mode = 'relay'
    if (!$PSBoundParameters.ContainsKey('World')) { $World = 'relay-01' }
    if (!$PSBoundParameters.ContainsKey('Port')) { $Port = 7880 }
}
if ($Workshop) {
    $mode = 'workshop'
    if (!$PSBoundParameters.ContainsKey('World')) { $World = 'workshop-01' }
    if (!$PSBoundParameters.ContainsKey('Port')) { $Port = 7879 }
}
$homeDir = Join-Path $root '.myworld'
$dir = Join-Path $homeDir "run-$World"
$exe = Join-Path $dir 'myworld-server.exe'
$info = Join-Path $dir 'process.json'
$invitations = Join-Path $homeDir "keys\world-$World"
$running = $null
$record = $null
if (Test-Path -LiteralPath $info) {
    $record = Get-Content -Raw -LiteralPath $info | ConvertFrom-Json
    $candidate = Get-Process -Id $record.pid -ErrorAction SilentlyContinue
    if ($candidate -and $candidate.Path -eq $exe -and $candidate.StartTime.ToUniversalTime().Ticks.ToString() -eq $record.startTicks) {
        $running = $candidate
    }
}
if ($Action -eq 'Next') {
    if (!$running -or $record.mode -ne $mode) { throw "Start the $mode world first." }
    Add-Type -AssemblyName System.Net.Http
    $handler = [System.Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false
    $handler.AllowAutoRedirect = $false
    $client = [System.Net.Http.HttpClient]::new($handler)
    try {
        $token = [System.IO.File]::ReadAllText((Join-Path $invitations 'operator.key'))
        $client.DefaultRequestHeaders.Authorization = [System.Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token)
        $body = [System.Net.Http.StringContent]::new((@{generation=$Generation} | ConvertTo-Json),[System.Text.Encoding]::UTF8,'application/json')
        $reply = $client.PostAsync("http://127.0.0.1:$([int]$record.port)/host/generation",$body).GetAwaiter().GetResult()
        $result = $reply.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
        if (!$reply.IsSuccessStatusCode) { throw "No handoff: $($result.error)" }
        Write-Output "Generation $($result.generation) at tick $($result.tick)"
        foreach ($name in $result.actors) { Write-Output "$invitations\join-$name.json" }
    } finally { $client.Dispose() }
    return
}
if ($Action -eq 'Stop') {
    if ($running) {
        Stop-Process -InputObject $running
        $running.WaitForExit()
        Write-Output "Stopped $World. Saved data retained."
    } else { Write-Output "$World is not running under this launcher." }
    return
}
if (-not $running) {
    if ($Action -eq 'Status') { Write-Output "$World is not running under this launcher."; return }
    $null = New-Item -ItemType Directory -Force -Path $dir
    $launchArgs = @($mode,$World,$Count,$Port)
    $resolvedLimits = $null
    if (!$Limits -and $record.limits) { $Limits = $record.limits }
    if (!$Limits -and ($Workshop -or $Relay -or $Lineage -or $Growth)) {
        $Limits = Join-Path $dir 'limits.json'
        if (!(Test-Path -LiteralPath $Limits)) {
            Copy-Item -LiteralPath (Join-Path $root "crates\myworld-server\examples\$mode-limits.json") -Destination $Limits
        }
    }
    if ($Limits) {
        $resolvedLimits = (Resolve-Path -LiteralPath $Limits).Path
        $launchArgs = @('--limits', ('"' + $resolvedLimits + '"')) + $launchArgs
    }
    Push-Location -LiteralPath $root
    try {
        cargo build --locked -p myworld-server
        if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
        Copy-Item -LiteralPath (Join-Path $root 'target\debug\myworld-server.exe') -Destination $exe
        $log = Join-Path $dir 'startup.log'
        $err = Join-Path $dir 'error.log'
        $running = Start-Process -FilePath $exe -WorkingDirectory $root -WindowStyle Hidden -PassThru -ArgumentList $launchArgs -RedirectStandardOutput $log -RedirectStandardError $err
        if ($running.HasExited) { throw (Get-Content -LiteralPath $err -Raw) }
        $record = @{pid=$running.Id;startTicks=$running.StartTime.ToUniversalTime().Ticks.ToString();port=$Port;count=$Count;limits=$resolvedLimits;mode=$mode}
        $record | ConvertTo-Json | Set-Content -LiteralPath $info -Encoding UTF8
        $until = [DateTime]::UtcNow.AddSeconds(45)
        do {
            Start-Sleep -Milliseconds 250
            if ($running.HasExited) { throw "Server stopped. See $err" }
            if ((Get-Content -Raw -LiteralPath $log) -match 'listening http') { break }
            if ([DateTime]::UtcNow -gt $until) { throw "Startup still pending. See $log and $err" }
        } while ($true)
    } finally { Pop-Location }
} elseif ($Limits -and $Action -eq 'Start') {
    Write-Warning 'Already running. Stop and restart the world to change limits.'
}
Write-Output "World $World   PID $($running.Id)   Explorers $($record.count)   http://127.0.0.1:$($record.port)/v1"
if ($record.limits) { Write-Output "Limits: $($record.limits)" }
Write-Output "Observer: $invitations\observer.html"
if ($record.mode -in 'lineage','growth') {
    $summary = Get-Content -Raw -LiteralPath (Join-Path $homeDir "runtime-$World.json") -Encoding UTF8 | ConvertFrom-Json
    Write-Output "Generation $($summary.state.generation)   Tick $($summary.state.tick)"
    Write-Output "Current private access files: $invitations\join-g$($summary.state.generation)-*.json"
} else {
    Write-Output "Private access files: $invitations\join-*.json"
}
