$ErrorActionPreference = 'Stop'

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot '..')
Push-Location $RepoRoot

try {
    $CoreCrates = @(
        'core-units',
        'doc-fold',
        'fluid-gloss',
        'read-wear',
        'span-anchor',
        'reader-pipeline'
    )

    $TreeArgs = @('+1.99.1-x86_64-pc-windows-msvc', 'tree', '-e', 'normal', '--prefix', 'none')
    foreach ($c in $CoreCrates) {
        $TreeArgs += @('-p', $c)
    }

    $TreeOutput = & cargo @TreeArgs 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Error "cargo tree failed:`n$($TreeOutput -join "`n")"
        exit 1
    }

    $Violations = @()
    foreach ($line in $TreeOutput) {
        $trimmed = $line.Trim()
        if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
        # Skip workspace header lines or blank separators; extract crate name token
        $pkgName = ($trimmed -split '\s+')[0]
        if ($pkgName -notin $CoreCrates) {
            $Violations += "Forbidden normal dependency in crates/: $trimmed"
        }
    }

    $ForbiddenPatterns = @('\bf32\b', '\bf64\b', 'std::time', 'std::fs', 'extern\s+crate\s+std')
    $SourceFiles = Get-ChildItem -Path (Join-Path $RepoRoot 'crates') -Recurse -Filter '*.rs' |
        Where-Object { $_.FullName -match '[\\/]src[\\/]' }

    foreach ($file in $SourceFiles) {
        $lines = Get-Content -Path $file.FullName
        for ($i = 0; $i -lt $lines.Count; $i++) {
            $lineText = $lines[$i]
            # Allow the single documented renderer-boundary method in core-units/src/lib.rs
            $isCoreUnits = $file.FullName -replace '\\', '/' -like '*/crates/core-units/src/lib.rs'
            if ($isCoreUnits -and ($lineText -match 'pub fn to_f32_px' -or $lineText -match 'as f32')) {
                continue
            }
            foreach ($pat in $ForbiddenPatterns) {
                if ($lineText -match $pat) {
                    $Violations += "Forbidden pattern '$pat' in $($file.FullName):$($i + 1): $lineText"
                }
            }
        }
    }

    if ($Violations.Count -gt 0) {
        Write-Host "FIREWALL VIOLATIONS DETECTED:" -ForegroundColor Red
        $Violations | ForEach-Object { Write-Host "  - $_" -ForegroundColor Red }
        exit 1
    }

    Write-Host "Firewall check passed: crates/ has zero forbidden dependencies or float/std patterns." -ForegroundColor Green
}
finally {
    Pop-Location
}
