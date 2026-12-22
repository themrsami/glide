# Compares Glide with Explorer's copy engine and robocopy.
# Usage: pwsh bench\bench.ps1 -Work C:\some\empty\folder [-Dest E:\folder] [-Set small,mixed,large] [-Rounds 3]
param([Parameter(Mandatory)][string]$Work, [string]$Dest, [string[]]$Set = @('small', 'mixed', 'large'), [int]$Rounds = 3)
$ErrorActionPreference = 'Stop'
$cli = Join-Path $PSScriptRoot '..\target\release\glide-cli.exe'
if (-not $Dest) { $Dest = Join-Path $Work 'dst' }
$src = Join-Path $Work 'src'
New-Item -ItemType Directory -Force $src, $Dest | Out-Null

function New-Tree($name, $dirs, $per, $min, $max) {
  $root = Join-Path $src $name
  if (Test-Path $root) { return }
  $r = [Random]::new(7); $pool = [byte[]]::new($max + 65536); $r.NextBytes($pool)
  for ($d = 0; $d -lt $dirs; $d++) {
    $p = Join-Path $root "g$([int][math]::Floor($d / 20))\d$d"
    [void][IO.Directory]::CreateDirectory($p)
    for ($f = 0; $f -lt $per; $f++) {
      $n = $r.Next($min, $max); $o = $r.Next(0, 65536)
      $s = [IO.File]::Create("$p\f$f.dat"); $s.Write($pool, $o, $n); $s.Close()
    }
  }
}
if ('small' -in $Set) { New-Tree 'small' 400 50 200 24000 }
if ('mixed' -in $Set) { New-Tree 'mixed' 60 50 1000 1500000 }
if ('large' -in $Set) { New-Tree 'large' 1 2 1500000000 1600000000 }

$shell = New-Object -ComObject Shell.Application
$methods = [ordered]@{
  explorer = { param($s, $d) $shell.NameSpace($d).CopyHere($s, 4 + 16 + 512 + 1024) }
  robocopy = { param($s, $d) robocopy $s (Join-Path $d (Split-Path $s -Leaf)) /E /MT:32 /NFL /NDL /NJH /NJS /NP | Out-Null }
  glide    = { param($s, $d) & $cli $s $d | Out-Null }
}
foreach ($k in $Set) {
  $s = Join-Path $src $k
  $want = (Get-ChildItem $s -Recurse -File | Measure-Object Length -Sum)
  $times = @{}
  for ($i = 0; $i -lt $Rounds; $i++) {
    foreach ($m in $methods.Keys) {
      $d = Join-Path $Dest "$k-$m"
      if (Test-Path $d) { Remove-Item -Recurse -Force $d }
      New-Item -ItemType Directory $d | Out-Null
      Start-Sleep -Milliseconds 1500
      $t = [Diagnostics.Stopwatch]::StartNew()
      & $methods[$m] $s $d
      $el = $t.Elapsed.TotalSeconds
      $got = (Get-ChildItem $d -Recurse -File | Measure-Object Length -Sum)
      if ($got.Count -ne $want.Count -or $got.Sum -ne $want.Sum) { Write-Warning "$m ${k}: got $($got.Count) files, wanted $($want.Count)" }
      $times[$m] += , $el
      Remove-Item -Recurse -Force $d
    }
  }
  foreach ($m in $methods.Keys) {
    $v = $times[$m] | Sort-Object
    '{0,-6} {1,-9} median {2,7:n2}s  best {3,7:n2}s  ({4} files, {5:n0} MB)' -f $k, $m, $v[[int][math]::Floor($v.Count / 2)], $v[0], $want.Count, ($want.Sum / 1MB)
  }
}
