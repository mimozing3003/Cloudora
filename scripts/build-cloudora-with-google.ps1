[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$DesktopClientJson
)

$ErrorActionPreference = 'Stop'
try {
    $definition = Get-Content -LiteralPath $DesktopClientJson -Raw | ConvertFrom-Json
    $client = $definition.installed
} catch {
    throw 'Select the downloaded JSON for a Google OAuth Desktop app client.'
}
if (!$client -or $client.client_id -notmatch '^[a-zA-Z0-9-]+\.apps\.googleusercontent\.com$' -or
    [string]::IsNullOrWhiteSpace($client.client_secret)) {
    throw 'The file must contain a Google OAuth Desktop app client ID and secret.'
}

$oldId = [Environment]::GetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_ID', 'Process')
$oldSecret = [Environment]::GetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET', 'Process')
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $env:CLOUDORA_RELEASE_GOOGLE_CLIENT_ID = $client.client_id
    $env:CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET = $client.client_secret
    $cargoBin = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo/bin'
    if (Test-Path -LiteralPath $cargoBin) { $env:Path = "$cargoBin;$env:Path" }
    npm.cmd run tauri -- build --bundles nsis
    if ($LASTEXITCODE -ne 0) { throw "Cloudora installer build exited with code $LASTEXITCODE." }
} finally {
    [Environment]::SetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_ID', $oldId, 'Process')
    [Environment]::SetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET', $oldSecret, 'Process')
    Pop-Location
}
