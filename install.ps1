# Written by render-install.py in github.com/ChenezDigital/build-tools from build-tools.toml: change those, then
# run it again, rather than editing this file.
# Cyberdog installer for Windows (x86_64 / ARM64). Works in Windows PowerShell 5.1 and PowerShell 7+.
#
#   irm https://raw.githubusercontent.com/ChenezDigital/cyberdog/main/install.ps1 | iex
#
# Environment variables:
#   CYBERDOG_VERSION         release tag to install, e.g. v0.1.0 (default: latest)
#   CYBERDOG_INSTALL_DIR     where to put cyberdog.exe (default: %LOCALAPPDATA%\Programs\Cyberdog)
#   CYBERDOG_REPO            GitHub repository to download from (default: ChenezDigital/cyberdog)
#   CYBERDOG_BASE_URL        download base URL; overrides CYBERDOG_REPO/CYBERDOG_VERSION (mirrors, testing)
#   CYBERDOG_NO_MODIFY_PATH  set to 1 to leave the user PATH alone
#   CYBERDOG_NO_SHORTCUT     set to 1 to skip the Start Menu shortcut
#
# Installing again updates Cyberdog in place; Cyberdog also updates itself from the same releases.

# Everything runs in a child scope: `irm | iex` executes in the caller's session, so preferences set
# here must not leak into it, and errors use `throw` because `exit` would close the caller's window.
& {
    $ErrorActionPreference = 'Stop'
    # Windows PowerShell 5.1 redraws the progress bar per chunk, which makes downloads very slow.
    $ProgressPreference = 'SilentlyContinue'
    Set-StrictMode -Version 2.0

    function Get-Setting([string]$Name, [string]$Default) {
        $value = [Environment]::GetEnvironmentVariable($Name)
        if ([string]::IsNullOrEmpty($value)) { return $Default }
        return $value
    }

    function Say([string]$Message) { Write-Host "cyberdog-install: $Message" }

    function Get-Target {
        # The machine-wide value is the native architecture even in an x86 or emulated x64 PowerShell.
        $arch = [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine')
        if ([string]::IsNullOrEmpty($arch)) { $arch = $env:PROCESSOR_ARCHITECTURE }
        switch ($arch) {
            'AMD64' { return 'x86_64-pc-windows-msvc' }
            'ARM64' { return 'aarch64-pc-windows-msvc' }
            default { throw "cyberdog-install: unsupported CPU architecture: $arch (supported: AMD64, ARM64)" }
        }
    }

    function Assert-SecureUrl([string]$Url) {
        if ($Url -like 'https://*') { return }
        if ($Url -like 'http://127.0.0.1*' -or $Url -like 'http://localhost*') { return }
        throw "cyberdog-install: refusing non-HTTPS URL: $Url"
    }

    function Get-File([string]$Url, [string]$OutFile) {
        Assert-SecureUrl $Url
        Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing
    }

    function Test-SamePath([string]$A, [string]$B) {
        return [string]::Equals($A.Trim().TrimEnd('\'), $B.Trim().TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
    }

    if ($PSVersionTable.PSVersion.Major -lt 5) {
        throw "cyberdog-install: PowerShell 5.1 or later is required (found $($PSVersionTable.PSVersion))"
    }
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
        throw 'cyberdog-install: this installer is for Windows; on Linux and macOS use install.sh'
    }

    # .NET Framework may not offer TLS 1.2 by default, and GitHub requires it.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = Get-Setting 'CYBERDOG_REPO' 'ChenezDigital/cyberdog'
    $version = Get-Setting 'CYBERDOG_VERSION' 'latest'
    $installDir = Get-Setting 'CYBERDOG_INSTALL_DIR' (Join-Path $env:LOCALAPPDATA 'Programs\Cyberdog')
    $target = Get-Target
    $asset = "cyberdog-$target.zip"

    $base = Get-Setting 'CYBERDOG_BASE_URL' ''
    if ($base -eq '') {
        if ($version -eq 'latest') {
            $base = "https://github.com/$repo/releases/latest/download"
        } else {
            $base = "https://github.com/$repo/releases/download/$version"
        }
    }
    $base = $base.TrimEnd('/')

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('cyberdog-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        $zip = Join-Path $tmp $asset
        Say "downloading $base/$asset"
        Get-File "$base/$asset" $zip
        Get-File "$base/$asset.sha256" "$zip.sha256"

        $expected = ((Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash
        if (-not [string]::Equals($expected, $actual, [StringComparison]::OrdinalIgnoreCase)) {
            throw "cyberdog-install: checksum mismatch for $asset (expected $expected, got $actual)"
        }
        Say 'checksum verified'

        Expand-Archive -LiteralPath $zip -DestinationPath $tmp -Force
        $src = Join-Path $tmp "cyberdog-$target"
        $newExe = Join-Path $src 'cyberdog.exe'
        if (-not (Test-Path -LiteralPath $newExe -PathType Leaf)) {
            throw "cyberdog-install: $asset does not contain cyberdog-$target\cyberdog.exe"
        }

        New-Item -ItemType Directory -Path $installDir -Force | Out-Null
        $dest = Join-Path $installDir 'cyberdog.exe'
        if (Test-Path -LiteralPath $dest) {
            # A running cyberdog.exe cannot be overwritten, but it can be renamed.
            Remove-Item -LiteralPath "$dest.old" -Force -ErrorAction SilentlyContinue
            Move-Item -LiteralPath $dest -Destination "$dest.old" -Force
        }
        Copy-Item -LiteralPath $newExe -Destination $dest -Force
        # Still in use when Cyberdog is running; Cyberdog removes it on its next start.
        Remove-Item -LiteralPath "$dest.old" -Force -ErrorAction SilentlyContinue
        foreach ($doc in @('LICENSE-MIT', 'LICENSE-APACHE', 'README.md')) {
            $file = Join-Path $src $doc
            if (Test-Path -LiteralPath $file) { Copy-Item -LiteralPath $file -Destination $installDir -Force }
        }

        # The release program is a windowed app: run it through a pipe so its version line comes back.
        $installed = (& $dest --version | Out-String).Trim()
        Say "installed $installed to $dest"

        if ((Get-Setting 'CYBERDOG_NO_SHORTCUT' '') -in @('', '0')) {
            $programs = [Environment]::GetFolderPath('Programs')
            $link = Join-Path $programs 'Cyberdog.lnk'
            $shell = New-Object -ComObject WScript.Shell
            $shortcut = $shell.CreateShortcut($link)
            $shortcut.TargetPath = $dest
            $shortcut.WorkingDirectory = $installDir
            $shortcut.Description = 'Dual-pane file transfer for the local disk and cloud storage'
            $shortcut.Save()
            Say "added Cyberdog to the Start Menu ($link)"
        }

        $onPath = $false
        foreach ($dir in ($env:Path -split ';')) {
            if ($dir -ne '' -and (Test-SamePath $dir $installDir)) { $onPath = $true }
        }
        if (-not $onPath) {
            if ((Get-Setting 'CYBERDOG_NO_MODIFY_PATH' '') -in @('', '0')) {
                $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
                $inUserPath = $false
                if ($userPath) {
                    foreach ($dir in ($userPath -split ';')) {
                        if ($dir -ne '' -and (Test-SamePath $dir $installDir)) { $inUserPath = $true }
                    }
                }
                if (-not $inUserPath) {
                    $newPath = if ($userPath) { $userPath.TrimEnd(';') + ";$installDir" } else { $installDir }
                    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
                    Say "added $installDir to your user PATH (new terminals pick it up)"
                }
                $env:Path = $env:Path.TrimEnd(';') + ";$installDir"
            } else {
                Say "$installDir is not on PATH; add it to start cyberdog from a terminal"
            }
        }

        Say 'Cyberdog uses rclone for connections; it offers to install it on first use'
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
