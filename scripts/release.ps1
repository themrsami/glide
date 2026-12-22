# Builds Glide and its installer into .\release, with checksums.
# The same script runs on GitHub Actions, so anyone can see how the download is made.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
function Run { $c, $rest = $args; & $c @rest; if ($LASTEXITCODE) { throw "$c failed with $LASTEXITCODE" } }

$version = (Get-Content package.json -Raw | ConvertFrom-Json).version
foreach ($f in 'src-tauri\Cargo.toml', 'setup\Cargo.toml', 'src-tauri\tauri.conf.json', 'setup\tauri.conf.json') {
  if (-not (Select-String -Path $f -SimpleMatch $version -Quiet)) { throw "$f is not at version $version" }
}

Run pnpm tauri build --no-bundle
Run cargo build --release -p glide-setup
Copy-Item target\release\glide-setup.exe target\release\uninstall.exe -Force
Run cargo build --release -p glide-setup --features payload

New-Item -ItemType Directory -Force release | Out-Null
Get-ChildItem release | Remove-Item
$setup = "release\Glide-Setup-$version.exe"
Copy-Item target\release\glide-setup.exe $setup
$sum = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
"$sum  Glide-Setup-$version.exe" | Set-Content release\SHA256SUMS.txt
Get-ChildItem release | Select-Object Name, Length
$sum