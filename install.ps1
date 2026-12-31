# Installs the Maypop CLI on Windows:
#
#   irm https://maypop.ai/install.ps1 | iex
#
# Downloads the prebuilt binary from GitHub Releases, checks its SHA-256
# checksum, puts it in %LOCALAPPDATA%\Programs\maypop and adds that folder to
# your user PATH. It needs no administrator rights.
#
#   MAYPOP_INSTALL_DIR   folder to install into
#   MAYPOP_VERSION       release to install, such as v1.2.3 (default latest)
#   MAYPOP_RELEASES_URL  releases page to download from, for a mirror
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    $releases = $env:MAYPOP_RELEASES_URL
    if (-not $releases) { $releases = 'https://github.com/basilica-digital/maypop-cli/releases' }
    $installDir = $env:MAYPOP_INSTALL_DIR
    if (-not $installDir) { $installDir = Join-Path $env:LOCALAPPDATA 'Programs\maypop' }

    # Windows on Arm runs this build through its x64 emulation.
    $target = 'x86_64-pc-windows-msvc'
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'maypop install: the Maypop CLI needs 64-bit Windows.'
    }

    $tag = $env:MAYPOP_VERSION
    if (-not $tag) {
        # GitHub redirects /releases/latest to /releases/tag/<tag>. Windows
        # PowerShell and PowerShell 7 name the final address differently.
        $response = (Invoke-WebRequest -UseBasicParsing -Method Head -Uri "$releases/latest").BaseResponse
        $final = if ($response.ResponseUri) { $response.ResponseUri } else { $response.RequestMessage.RequestUri }
        $tag = $final.AbsolutePath.Split('/')[-1]
    }
    $tag = 'v' + $tag.TrimStart('v')
    if ($tag -notmatch '^v\d') {
        throw "maypop install: could not read the latest version from $releases/latest"
    }

    $archive = "maypop-$tag-$target.zip"
    $work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Write-Host "Downloading Maypop CLI $tag for $target"
        $zip = Join-Path $work $archive
        Invoke-WebRequest -UseBasicParsing -Uri "$releases/download/$tag/$archive" -OutFile $zip
        Invoke-WebRequest -UseBasicParsing -Uri "$releases/download/$tag/$archive.sha256" -OutFile "$zip.sha256"

        $expected = ((Get-Content -Raw "$zip.sha256").Trim() -split '\s+')[0]
        $actual = (Get-FileHash $zip -Algorithm SHA256).Hash
        if (-not $expected -or $expected -ne $actual) {
            throw "maypop install: the checksum of $archive does not match; nothing was installed."
        }

        Expand-Archive -Path $zip -DestinationPath (Join-Path $work 'out')
        New-Item -ItemType Directory -Force -Path $installDir | Out-Null
        $exe = Join-Path $installDir 'maypop.exe'
        Copy-Item -Force (Join-Path $work 'out/maypop.exe') $exe
    } finally {
        Remove-Item -Recurse -Force $work
    }
    Write-Host "Installed Maypop CLI $tag to $exe"

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $installDir) {
        $newPath = (@($userPath, $installDir) | Where-Object { $_ }) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Write-Host "Added $installDir to your PATH. Terminals that are already open need a restart."
    }
    if (($env:Path -split ';') -notcontains $installDir) { $env:Path = "$installDir;$env:Path" }

    Write-Host ''
    Write-Host 'Next, sign in with: maypop auth'
}
