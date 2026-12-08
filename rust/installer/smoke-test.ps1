[CmdletBinding()]
param(
    [string]$SetupPath
)

$ErrorActionPreference = 'Stop'
$RuleName = 'PC-Remote-TCP-47800'
$InstallDir = Join-Path $env:ProgramFiles 'PC Remote'
$InstalledExe = Join-Path $InstallDir 'pc-remote-server.exe'
$Uninstaller = Join-Path $InstallDir 'unins000.exe'
$DesktopShortcut = Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'PC Remote.lnk'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RunValueName = 'PC Remote Server'
$ExpectedAutostart = '"' + $InstalledExe + '"'

if (-not $SetupPath) {
    $setup = Get-ChildItem -Path (Join-Path $PSScriptRoot 'output') -Filter '*.exe' -File |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
    if (-not $setup) {
        throw "No setup executable found in $PSScriptRoot\output"
    }
    $SetupPath = $setup.FullName
}
if (-not (Test-Path $SetupPath)) {
    throw "Setup executable not found: $SetupPath"
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'The installer smoke test must run elevated'
}

if (Get-NetFirewallRule -DisplayName $RuleName -ErrorAction SilentlyContinue) {
    throw "Firewall rule '$RuleName' already exists before the smoke test"
}
if (Test-Path $InstallDir) {
    throw "Install directory already exists before the smoke test: $InstallDir"
}
if (Test-Path $DesktopShortcut) {
    throw "Desktop shortcut already exists before the smoke test: $DesktopShortcut"
}
if ((Get-ItemProperty -LiteralPath $RunKey -ErrorAction SilentlyContinue).$RunValueName) {
    throw "Autostart entry already exists before the smoke test: $RunValueName"
}

function Assert-Autostart {
    $command = (Get-ItemProperty -LiteralPath $RunKey -ErrorAction SilentlyContinue).$RunValueName
    if ($command -ne $ExpectedAutostart) {
        throw "Autostart entry is '$command', expected '$ExpectedAutostart'"
    }
}

function Assert-FirewallRule {
    $rule = Get-NetFirewallRule -DisplayName $RuleName -ErrorAction Stop
    if ("$($rule.Enabled)" -ne 'True') { throw "Firewall rule is not enabled" }
    if ("$($rule.Direction)" -ne 'Inbound') { throw "Firewall rule is not inbound" }
    if ("$($rule.Action)" -ne 'Allow') { throw "Firewall rule is not an allow rule" }

    $profile = "$($rule.Profile)"
    if ($profile -notmatch 'Domain' -or $profile -notmatch 'Private') {
        throw "Firewall rule profiles are '$profile', expected Domain and Private"
    }
    if ($profile -match 'Public') {
        throw "Firewall rule unexpectedly applies to the Public profile"
    }

    $portFilter = $rule | Get-NetFirewallPortFilter
    if ("$($portFilter.Protocol)" -ne 'TCP' -or "$($portFilter.LocalPort)" -ne '47800') {
        throw "Firewall rule has protocol/port '$($portFilter.Protocol)/$($portFilter.LocalPort)'"
    }

    $addresses = @(($rule | Get-NetFirewallAddressFilter).RemoteAddress)
    if ($addresses -notcontains 'LocalSubnet') {
        throw "Firewall rule remote addresses are '$($addresses -join ', ')', expected LocalSubnet"
    }
}

try {
    $install = Start-Process -FilePath $SetupPath `
        -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-' `
        -Wait -PassThru
    if ($install.ExitCode -ne 0) {
        throw "Installer exited with code $($install.ExitCode)"
    }
    if (-not (Test-Path $InstalledExe)) {
        throw "Installed server was not found: $InstalledExe"
    }
    if (-not (Test-Path $DesktopShortcut)) {
        throw "Desktop shortcut was not created: $DesktopShortcut"
    }
    Assert-FirewallRule
    Assert-Autostart

    $uninstall = Start-Process -FilePath $Uninstaller `
        -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' `
        -Wait -PassThru
    if ($uninstall.ExitCode -ne 0) {
        throw "Uninstaller exited with code $($uninstall.ExitCode)"
    }
    if (Test-Path $InstallDir) {
        throw "Install directory still exists after uninstall: $InstallDir"
    }
    if (Get-NetFirewallRule -DisplayName $RuleName -ErrorAction SilentlyContinue) {
        throw "Firewall rule still exists after uninstall: $RuleName"
    }
    if (Test-Path $DesktopShortcut) {
        throw "Desktop shortcut still exists after uninstall: $DesktopShortcut"
    }
    if ((Get-ItemProperty -LiteralPath $RunKey -ErrorAction SilentlyContinue).$RunValueName) {
        throw "Autostart entry still exists after uninstall: $RunValueName"
    }

    Write-Host 'Installer smoke test passed: installed, firewall rule, desktop shortcut and autostart present, uninstalled, cleanup verified.'
}
finally {
    # Keep a failed smoke test from leaving a firewall rule or Program Files
    # directory behind on a developer machine or a reusable runner.
    if (Test-Path $InstallDir) {
        $cleanupUninstaller = Join-Path $InstallDir 'unins000.exe'
        if (Test-Path $cleanupUninstaller) {
            Start-Process -FilePath $cleanupUninstaller `
                -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' `
                -Wait
        }
    }
    if (Get-NetFirewallRule -DisplayName $RuleName -ErrorAction SilentlyContinue) {
        Remove-NetFirewallRule -DisplayName $RuleName -ErrorAction SilentlyContinue
    }
    if (Test-Path $DesktopShortcut) {
        Remove-Item -LiteralPath $DesktopShortcut -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path $RunKey) {
        Remove-ItemProperty -LiteralPath $RunKey -Name $RunValueName -ErrorAction SilentlyContinue
    }
}
