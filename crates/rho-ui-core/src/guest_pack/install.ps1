# Installs the guest pack of a rho-ui release into this machine's rho home,
# on Windows: what `here.rs` does, for a person to run. The docs site
# serves it, and install.sh for Linux and macOS:
#
#   irm https://matthewyjiang.github.io/rho-ui/install-guest.ps1 | iex
#
# $env:RHO_HOME is the rho home (.rho in your user folder), and
# $env:RHO_UI_VERSION = "0.30.0" installs that release's instead of the
# newest. Works in Windows PowerShell 5.1 and PowerShell 7.

# In a script block, so `irm | iex` leaves none of its settings, variables
# or functions in your session.
& {
    Set-StrictMode -Off
    $ErrorActionPreference = "Stop"
    # Windows PowerShell's download progress bar slows the download many times over.
    $ProgressPreference = "SilentlyContinue"

    $Releases = "https://github.com/matthewyjiang/rho-ui/releases"
    $Pack = "rho-ui-guest-v1.zip"
    $Record = "rho-ui-guest-v1.release"
    # The seconds a download may stand still: STALL_SECS in guest_pack.rs.
    # Windows PowerShell has no such limit once a download has begun.
    $Limits = @{ TimeoutSec = 60 }
    if ((Get-Command Invoke-WebRequest).Parameters.ContainsKey("OperationTimeoutSeconds")) {
        $Limits.OperationTimeoutSeconds = 60
    }

    # The bytes of the release's file $Name. In memory, so a download that
    # fails or is stopped leaves nothing on the disk.
    function Get-Asset($Name) {
        try {
            # Unless asked for a file, GitHub says there is none with a page
            # of over 64 KB, at which Windows PowerShell drops the answer.
            $Accept = @{ Accept = "application/octet-stream" }
            $Response = Invoke-WebRequest -UseBasicParsing @Limits -Headers $Accept -Uri "$Releases/download/v$Version/$Name"
        } catch {
            if ([int]$_.Exception.Response.StatusCode -eq 404) { throw $Unreleased }
            throw
        }
        , $Response.RawContentStream.ToArray()
    }

    try {
        $IsWindowsHost = if (Get-Variable -Name IsWindows -ErrorAction SilentlyContinue) { $IsWindows } else { $true }
        if (-not $IsWindowsHost) {
            throw "this is for Windows. On Linux or macOS, use install-guest.sh"
        }

        # As rho finds it. $HOME can be another folder, on a network drive.
        $RhoHome = if ($env:RHO_HOME) {
            $env:RHO_HOME
        } else {
            [IO.Path]::Combine($(if ($env:HOME) { $env:HOME } else { $env:USERPROFILE }), ".rho")
        }
        # .NET takes a relative path from the folder PowerShell started in.
        $RhoHome = [IO.Path]::Combine((Get-Location -PSProvider FileSystem).ProviderPath, $RhoHome)
        if (-not [IO.Directory]::Exists($RhoHome)) {
            throw "there is no $RhoHome. Run this on the machine that runs the session, as the user who runs Rho there, with RHO_HOME set if Rho has it set"
        }

        $Version = "$env:RHO_UI_VERSION" -replace "^(v|latest$)", ""
        if (-not $Version) {
            # The newest release's page names it in its address, so both
            # files come from one release, whatever is published meanwhile.
            $Page = (Invoke-WebRequest -UseBasicParsing @Limits -Method Head -Uri "$Releases/latest").BaseResponse
            # Windows PowerShell's, then PowerShell 7's.
            $Address = if ($Page.ResponseUri) { $Page.ResponseUri } else { $Page.RequestMessage.RequestUri }
            if ("$Address" -notmatch "/tag/v([0-9A-Za-z.+-]+)$") { throw "GitHub named no release" }
            $Version = $Matches[1]
        }
        $Unreleased = "there is none for Rho UI $Version. The first is 0.25.0's"

        Write-Host "Downloading the guest page of Rho UI $Version..."
        $Lines = [Text.Encoding]::ASCII.GetString((Get-Asset "SHA256SUMS")) -split "\r?\n"
        $Sums = @($Lines | ForEach-Object { $Sum, $Name = $_ -split "\s+", 2; if ($Name -eq $Pack) { $Sum } })
        if ($Sums.Count -ne 1) { throw $Unreleased }
        $Bytes = Get-Asset $Pack
        $Sha256 = [Security.Cryptography.SHA256]::Create()
        $Actual = [BitConverter]::ToString($Sha256.ComputeHash($Bytes)) -replace "-", ""
        if ($Actual -ne $Sums[0]) { throw "the download doesn't match its checksum" }

        $Guest = [IO.Path]::Combine($RhoHome, "guest")
        $Stage = [IO.Path]::Combine($Guest, ".rho-ui-$([Guid]::NewGuid())")
        $Swapping = $false
        $Installed = $false
        try {
            [IO.Directory]::CreateDirectory($Stage) | Out-Null
            [IO.File]::WriteAllBytes("$Stage\$Pack", $Bytes)
            [IO.File]::WriteAllText("$Stage\$Record", "$Version`n")
            $Swapping = $true
            # Windows won't overwrite a file the daemon has open, but will
            # rename it. The record goes first and comes last: without one,
            # rho-ui downloads the pack again.
            foreach ($Name in $Record, $Pack) {
                if ([IO.File]::Exists("$Guest\$Name")) {
                    [IO.File]::Move("$Guest\$Name", "$Stage\$Name.old")
                }
            }
            foreach ($Name in $Pack, $Record) {
                [IO.File]::Move("$Stage\$Name", "$Guest\$Name")
            }
            $Installed = $true
        } finally {
            # Here, as Ctrl+C runs no catch. What left the stage folder is new.
            if ($Swapping -and -not $Installed) {
                foreach ($Name in $Pack, $Record) {
                    if (-not [IO.File]::Exists("$Stage\$Name")) {
                        [IO.File]::Delete("$Guest\$Name")
                    }
                    if ([IO.File]::Exists("$Stage\$Name.old")) {
                        [IO.File]::Move("$Stage\$Name.old", "$Guest\$Name")
                    }
                }
            }
            Remove-Item -Recurse -Force -LiteralPath $Stage -ErrorAction SilentlyContinue
        }
        # What a killed install left. One under way writes to its folder.
        Get-ChildItem -Force -Directory -LiteralPath $Guest -Filter ".rho-ui-*" -ErrorAction SilentlyContinue |
            Where-Object {
                $Files = @($_) + @(Get-ChildItem -Force -LiteralPath $_.FullName -ErrorAction SilentlyContinue)
                -not ($Files | Where-Object LastWriteTime -gt (Get-Date).AddHours(-1))
            } |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        Write-Host "Installed the guest page of Rho UI ${Version}: $Guest\$Pack"
    } catch {
        # Not thrown on: PowerShell would print the script's lines around it.
        $Why = $_.Exception.GetBaseException().Message.Trim()
        Write-Host -ForegroundColor Red "error: the guest page wasn't installed: $Why"
    }
}
