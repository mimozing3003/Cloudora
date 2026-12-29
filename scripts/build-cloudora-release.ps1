[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [uri]$ManifestUrl,

    [Parameter(Mandatory)]
    [string]$PublicKeyFile,

    [string]$DesktopClientJson
)

$ErrorActionPreference = 'Stop'
if (!$ManifestUrl.IsAbsoluteUri -or $ManifestUrl.Scheme -ne 'https' -or
    $ManifestUrl.UserInfo -or $ManifestUrl.Fragment -or $ManifestUrl.Query -or
    [IO.Path]::GetFileName($ManifestUrl.AbsolutePath) -ne 'latest.json') {
    throw 'Use an HTTPS release endpoint ending in latest.json, without credentials, a query, or a fragment.'
}
if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) {
    throw 'Set TAURI_SIGNING_PRIVATE_KEY in the build process to the signing key path or value.'
}
$publicKey = (Get-Content -LiteralPath $PublicKeyFile -Raw).Trim()
if (!$publicKey) { throw 'The Tauri update public key is empty.' }

$oldId = [Environment]::GetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_ID', 'Process')
$oldSecret = [Environment]::GetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET', 'Process')
$overlay = Join-Path ([IO.Path]::GetTempPath()) ("cloudora-release-" + [guid]::NewGuid() + ".json")
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($DesktopClientJson) {
        $client = (Get-Content -LiteralPath $DesktopClientJson -Raw | ConvertFrom-Json).installed
        if (!$client -or $client.client_id -notmatch '^[a-zA-Z0-9-]+\.apps\.googleusercontent\.com$' -or
            [string]::IsNullOrWhiteSpace($client.client_secret)) {
            throw 'Use the downloaded JSON for the Cloudora Google OAuth Desktop app client.'
        }
        $env:CLOUDORA_RELEASE_GOOGLE_CLIENT_ID = $client.client_id
        $env:CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET = $client.client_secret
    }

    $configuration = @{
        bundle = @{ createUpdaterArtifacts = $true }
        plugins = @{
            updater = @{
                endpoints = @($ManifestUrl.AbsoluteUri)
                pubkey = $publicKey
                windows = @{ installMode = 'passive' }
            }
        }
    }
    [IO.File]::WriteAllText($overlay, ($configuration | ConvertTo-Json -Depth 8))
    $cargoBin = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo/bin'
    if (Test-Path -LiteralPath $cargoBin) { $env:Path = "$cargoBin;$env:Path" }
    npm.cmd run tauri -- build --bundles nsis --config $overlay
    if ($LASTEXITCODE -ne 0) { throw "Signed Cloudora installer build exited with code $LASTEXITCODE." }

    $version = (Get-Content -LiteralPath 'src-tauri/tauri.conf.json' -Raw | ConvertFrom-Json).version
    $bundle = 'src-tauri/target/release/bundle/nsis'
    $installer = "Cloudora_${version}_x64-setup.exe"
    $signature = (Get-Content -LiteralPath (Join-Path $bundle "$installer.sig") -Raw).Trim()
    if (!$signature -or !(Test-Path -LiteralPath (Join-Path $bundle $installer))) {
        throw 'The signed x64 installer and its signature were not both produced.'
    }

    $manifest = @{
        version = $version
        platforms = @{
            'windows-x86_64' = @{
                url = ([uri]::new($ManifestUrl, $installer)).AbsoluteUri
                signature = $signature
            }
        }
    }
    $destination = Join-Path $bundle 'latest.json'
    [IO.File]::WriteAllText((Join-Path (Get-Location) $destination), ($manifest | ConvertTo-Json -Depth 8))
    Write-Output "Release files are ready in $bundle. Upload the installer before publishing latest.json."
} finally {
    [Environment]::SetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_ID', $oldId, 'Process')
    [Environment]::SetEnvironmentVariable('CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET', $oldSecret, 'Process')
    if (Test-Path -LiteralPath $overlay) { Remove-Item -LiteralPath $overlay }
    Pop-Location
}
