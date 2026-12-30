# Run from the repository root. Never connect to the machine's running cluster.
param([string]$PgBin = 'C:\Program Files\PostgreSQL\16\bin')
$ErrorActionPreference = 'Stop'
$initdb = Join-Path $PgBin 'initdb.exe'
$pgCtl = Join-Path $PgBin 'pg_ctl.exe'
if (!(Test-Path -LiteralPath $initdb) -or !(Test-Path -LiteralPath $pgCtl)) {
    throw 'Use -PgBin to specify the PostgreSQL bin directory.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $root 'target'
$null = New-Item -ItemType Directory -Path $target -Force
if ((Get-Item -LiteralPath $target).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Refusing to create a test cluster through a reparse point.'
}
$dir = Join-Path $target ('pg-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $dir
$data = Join-Path $dir 'data'
$pwfile = Join-Path $dir 'pw'
$log = Join-Path $dir 'postgres.log'
$oldUrl = $env:MYWORLD_TEST_DATABASE_URL

Push-Location -LiteralPath $root
try {
    $pw = [guid]::NewGuid().ToString('N')
    [IO.File]::WriteAllText($pwfile, $pw, [Text.Encoding]::ASCII)
    & $initdb -D $data -U myworld_test -A scram-sha-256 --pwfile=$pwfile --locale=C -E UTF8
    if ($LASTEXITCODE -ne 0) { throw 'initdb failed' }
    Remove-Item -LiteralPath $pwfile

    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try { $port = $listener.LocalEndpoint.Port } finally { $listener.Stop() }
    & $pgCtl -D $data -l $log -o "-h 127.0.0.1 -p $port" -w start
    if ($LASTEXITCODE -ne 0) {
        if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 12 }
        throw 'pg_ctl start failed'
    }

    $env:MYWORLD_TEST_DATABASE_URL = "postgres://myworld_test:$pw@127.0.0.1:$port/postgres?sslmode=disable"
    cargo test --locked -p myworld-postgres --test postgres -- --ignored
    if ($LASTEXITCODE -ne 0) { throw 'PostgreSQL integration test failed' }
    cargo test --locked -p myworld-genesis --lib -- --ignored
    if ($LASTEXITCODE -ne 0) { throw 'PostgreSQL genesis test failed' }
    cargo test --locked -p myworld-server --lib -- --ignored
    if ($LASTEXITCODE -ne 0) { throw 'PostgreSQL runtime test failed' }
} finally {
    $env:MYWORLD_TEST_DATABASE_URL = $oldUrl
    Pop-Location
    if (Test-Path -LiteralPath (Join-Path $data 'postmaster.pid')) {
        & $pgCtl -D $data -m fast -w stop
        if ($LASTEXITCODE -ne 0) { throw "Test cluster did not stop. Retaining $dir" }
    }
    $actual = (Resolve-Path -LiteralPath $dir).Path
    if ($actual -ne $dir -or (Split-Path -Parent $actual) -ne $target -or
        (Split-Path -Leaf $actual) -notmatch '^pg-test-[a-f0-9]{32}$' -or
        ((Get-Item -LiteralPath $actual).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Refusing to remove unexpected directory.'
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
