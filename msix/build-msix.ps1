param(
    [string]$Version = "1.2.2.0",
    [string]$OutDir = "F:\opendance\modelseed-tools\ru-open-skydive\msix\dist"
)

$ErrorActionPreference = "Stop"

$SdkBin = "C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64"
$MakeAppx = Join-Path $SdkBin "makeappx.exe"
$MakePri  = Join-Path $SdkBin "makepri.exe"

$RepoRoot = "F:\opendance\modelseed-tools\ru-open-skydive"
$NativeDir = Join-Path $RepoRoot "native\src-tauri"
$ReleaseDir = Join-Path $NativeDir "target\release"
$IconsDir = Join-Path $NativeDir "icons"
$StageDir = Join-Path $RepoRoot "msix\stage"

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir, (Join-Path $StageDir "Assets"), (Join-Path $StageDir "resources\ocr"), $OutDir | Out-Null

# 1. Copy native binaries
Copy-Item (Join-Path $ReleaseDir "ru-skydive.exe") (Join-Path $StageDir "ru-skydive.exe") -Force
Copy-Item (Join-Path $ReleaseDir "ru-skydive-mcp.exe") (Join-Path $StageDir "ru-skydive-mcp.exe") -Force
Copy-Item (Join-Path $NativeDir "binaries\cua-driver-x86_64-pc-windows-msvc.exe") (Join-Path $StageDir "cua-driver.exe") -Force

# 2. Copy bundled offline PP-OCRv5 resources (resolved via exe_dir\resources\ocr)
Copy-Item (Join-Path $NativeDir "resources\ocr\*") (Join-Path $StageDir "resources\ocr") -Force

# 3. Generate razor-sharp MSIX visual assets from 512x512 icon.png
Add-Type -AssemblyName System.Drawing
$srcIconPath = Join-Path $IconsDir "icon.png"
$srcImg = [System.Drawing.Image]::FromFile($srcIconPath)

function Save-ResizedPng([System.Drawing.Image]$img, [int]$w, [int]$h, [string]$dest, [switch]$TileBg) {
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    if ($TileBg) {
        $g.Clear([System.Drawing.Color]::FromArgb(255, 11, 16, 32))
        $pad = [int]([Math]::Min($w, $h) * 0.16)
        $side = [Math]::Min($w, $h) - 2 * $pad
        $x = [int](($w - $side) / 2)
        $y = [int](($h - $side) / 2)
        $g.DrawImage($img, $x, $y, $side, $side)
    } else {
        $g.Clear([System.Drawing.Color]::Transparent)
        $g.DrawImage($img, 0, 0, $w, $h)
    }
    $g.Dispose()
    $bmp.Save($dest, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

$assetsDir = Join-Path $StageDir "Assets"
Save-ResizedPng $srcImg 50  50  (Join-Path $assetsDir "StoreLogo.scale-100.png")
Save-ResizedPng $srcImg 100 100 (Join-Path $assetsDir "StoreLogo.scale-200.png")
Save-ResizedPng $srcImg 200 200 (Join-Path $assetsDir "StoreLogo.scale-400.png")

Save-ResizedPng $srcImg 44  44  (Join-Path $assetsDir "Square44x44Logo.scale-100.png")
Save-ResizedPng $srcImg 88  88  (Join-Path $assetsDir "Square44x44Logo.scale-200.png")
Save-ResizedPng $srcImg 44  44  (Join-Path $assetsDir "Square44x44Logo.targetsize-44_altform-unplated.png")
Save-ResizedPng $srcImg 256 256 (Join-Path $assetsDir "Square44x44Logo.targetsize-256_altform-unplated.png")

Save-ResizedPng $srcImg 71  71  (Join-Path $assetsDir "Square71x71Logo.scale-100.png")
Save-ResizedPng $srcImg 142 142 (Join-Path $assetsDir "Square71x71Logo.scale-200.png")

Save-ResizedPng $srcImg 150 150 (Join-Path $assetsDir "Square150x150Logo.scale-100.png")
Save-ResizedPng $srcImg 300 300 (Join-Path $assetsDir "Square150x150Logo.scale-200.png")

Save-ResizedPng $srcImg 310 310 (Join-Path $assetsDir "Square310x310Logo.scale-100.png")

Save-ResizedPng $srcImg 310 150 (Join-Path $assetsDir "Wide310x150Logo.scale-100.png") -TileBg
Save-ResizedPng $srcImg 620 300 (Join-Path $assetsDir "Wide310x150Logo.scale-200.png") -TileBg
$srcImg.Dispose()

# 4. Write AppxManifest.xml with exact Microsoft Partner Center Store identity
$manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap5="http://schemas.microsoft.com/appx/manifest/uap/windows10/5"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap uap5 rescap">

  <Identity
    Name="modelseed.ru-skydive"
    Publisher="CN=0E7EA053-D679-4231-83DC-BC7EE20AA98C"
    Version="$Version"
    ProcessorArchitecture="x64" />

  <Properties>
    <DisplayName>ru-skydive</DisplayName>
    <PublisherDisplayName>modelseed</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>

  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>

  <Resources>
    <Resource Language="en-US" />
    <Resource Language="ru-RU" />
  </Resources>

  <Applications>
    <Application Id="RuSkydive" Executable="ru-skydive.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements
        DisplayName="ru-skydive"
        Description="Native Rust AI Desktop Agent &amp; Windows MCP Server (MIT)"
        BackgroundColor="#0B1020"
        Square150x150Logo="Assets\Square150x150Logo.png"
        Square44x44Logo="Assets\Square44x44Logo.png">
        <uap:DefaultTile
          Wide310x150Logo="Assets\Wide310x150Logo.png"
          Square71x71Logo="Assets\Square71x71Logo.png"
          Square310x310Logo="Assets\Square310x310Logo.png"
          ShortName="ru-skydive" />
      </uap:VisualElements>
      <Extensions>
        <uap5:Extension Category="windows.appExecutionAlias">
          <uap5:AppExecutionAlias>
            <uap5:ExecutionAlias Alias="ru-skydive.exe" />
          </uap5:AppExecutionAlias>
        </uap5:Extension>
      </Extensions>
    </Application>
  </Applications>

  <Capabilities>
    <Capability Name="internetClient" />
    <rescap:Capability Name="runFullTrust" />
  </Capabilities>
</Package>
"@

$manifestPath = Join-Path $StageDir "AppxManifest.xml"
[System.IO.File]::WriteAllText($manifestPath, $manifest, (New-Object System.Text.UTF8Encoding($false)))

# 5. Generate unified resources.pri (no split scale PRI files for single .msix upload)
$priCfg = Join-Path $RepoRoot "msix\priconfig.xml"
& $MakePri createconfig /cf $priCfg /dq en-US /o
if ($LASTEXITCODE -ne 0) { throw "makepri createconfig failed" }

[xml]$priXml = Get-Content -Raw -Path $priCfg
$pkgNode = $priXml.SelectSingleNode("//packaging")
if ($null -ne $pkgNode) { [void]$pkgNode.ParentNode.RemoveChild($pkgNode) }
$priXml.Save($priCfg)

& $MakePri new /pr $StageDir /cf $priCfg /mn $manifestPath /of (Join-Path $StageDir "resources.pri") /o
if ($LASTEXITCODE -ne 0) { throw "makepri new failed" }

# 6. Pack unsigned MSIX for Microsoft Store automatic signing
$msixPath = Join-Path $OutDir "ru-skydive_${Version}_x64.msix"
if (Test-Path $msixPath) { Remove-Item -Force $msixPath }
& $MakeAppx pack /d $StageDir /p $msixPath /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed" }

$fi = Get-Item $msixPath
$hash = (Get-FileHash -Algorithm SHA256 $msixPath).Hash
Write-Output "BUILT_MSIX: $($fi.FullName) ($($fi.Length) bytes) SHA256=$hash"
