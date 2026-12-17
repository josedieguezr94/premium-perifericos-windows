# Draws assets\app.ico (the program's icon: two batteries on a dark tile) at the sizes Windows uses.
# Run again only to change the design: .\scripts\icono.ps1
Add-Type -AssemblyName System.Drawing
$out = Join-Path $PSScriptRoot '..\assets\app.ico'

function New-RoundPath([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
  $p = New-Object System.Drawing.Drawing2D.GraphicsPath
  $d = 2 * $r
  $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
  $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
  $p.CloseFigure(); $p
}

function New-Png([int]$s) {
  $bmp = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
  $g.Clear([System.Drawing.Color]::Transparent)
  $tile = New-RoundPath 0 0 $s $s ($s * 0.22)
  $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 0x1F, 0x29, 0x37))), $tile)
  $white = [System.Drawing.Color]::FromArgb(255, 0xF3, 0xF4, 0xF6)
  $levels = @(@(0.78, $white), @(0.45, [System.Drawing.Color]::FromArgb(255, 0x6C, 0xCB, 0x5F)))
  $w = $s * 0.25; $gap = $s * 0.10; $left = ($s - (2 * $w + $gap)) / 2
  $top = $s * 0.18; $h = $s * 0.66; $t = [math]::Max(1.0, $s * 0.045); $nub = $s * 0.06
  for ($i = 0; $i -lt 2; $i++) {
    $x = $left + $i * ($w + $gap)
    $pen = New-Object System.Drawing.Pen $white, $t
    $g.FillRectangle((New-Object System.Drawing.SolidBrush $white), [float]($x + $w * 0.3), [float]$top, [float]($w * 0.4), [float]($nub + $t))
    $body = New-RoundPath ($x + $t / 2) ($top + $nub + $t / 2) ($w - $t) ($h - $nub - $t) ($w * 0.2)
    $g.DrawPath($pen, $body)
    $inset = $t * 2.2
    $innerH = $h - $nub - 2 * $inset
    $fillH = $innerH * $levels[$i][0]
    $fill = New-RoundPath ($x + $inset) ($top + $nub + $inset + $innerH - $fillH) ($w - 2 * $inset) $fillH ([math]::Max(0.5, $w * 0.1))
    $g.FillPath((New-Object System.Drawing.SolidBrush $levels[$i][1]), $fill)
  }
  $g.Dispose()
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
  , $ms.ToArray()
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 256
$images = foreach ($s in $sizes) { , (New-Png $s) }
$fs = [System.IO.File]::Create($out); $bw = New-Object System.IO.BinaryWriter $fs
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  $s = $sizes[$i]; $len = $images[$i].Length
  $bw.Write([byte]($s % 256)); $bw.Write([byte]($s % 256)); $bw.Write([byte]0); $bw.Write([byte]0)
  $bw.Write([uint16]1); $bw.Write([uint16]32); $bw.Write([uint32]$len); $bw.Write([uint32]$offset)
  $offset += $len
}
foreach ($img in $images) { $bw.Write($img) }
$bw.Close()
"Escrito $out ($((Get-Item $out).Length) bytes)"
