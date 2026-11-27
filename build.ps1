param([string]$Destination)
$ErrorActionPreference = 'Stop'
if (!$Destination) { $Destination = Join-Path $PSScriptRoot 'bin\Proxy.exe' }
$Destination = [IO.Path]::GetFullPath($Destination)
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Destination)) | Out-Null
Push-Location -LiteralPath $PSScriptRoot
try {
    if (!(Test-Path -LiteralPath 'node_modules/esbuild/package.json')) {
        & npm.cmd ci
        if ($LASTEXITCODE -ne 0) { throw 'Dependency restore failed' }
    }
    & npx.cmd --no-install esbuild service.cjs --bundle --platform=node --target=node22 --format=cjs --outfile=service.bundle.cjs --legal-comments=inline
    if ($LASTEXITCODE -ne 0) { throw 'Service bundle failed' }

    $runtimeExe = Get-Command node.exe -CommandType Application | Select-Object -First 1 -ExpandProperty Source
    if (!(Test-Path -LiteralPath 'node.exe.gz')) {
        $inputFile = [IO.File]::OpenRead($runtimeExe)
        $outputFile = [IO.File]::Create((Join-Path $PSScriptRoot 'node.exe.gz'))
        $gzip = [IO.Compression.GZipStream]::new($outputFile, [IO.Compression.CompressionLevel]::Optimal)
        try { $inputFile.CopyTo($gzip) } finally { $gzip.Dispose(); $outputFile.Dispose(); $inputFile.Dispose() }
    }
    $notices = [Collections.Generic.List[string]]::new()
    $nodeLicense = Join-Path (Split-Path -Parent $runtimeExe) 'LICENSE'
    $notices.Add('Node.js runtime')
    $notices.Add([IO.File]::ReadAllText($nodeLicense))
    foreach ($package in 'https-proxy-agent','http-proxy-agent','agent-base','debug','ms') {
        $licensePath = Join-Path $PSScriptRoot ('node_modules\' + $package + '\LICENSE')
        if (!(Test-Path -LiteralPath $licensePath)) { $licensePath = Join-Path $PSScriptRoot ('node_modules\' + $package + '\license.md') }
        if (Test-Path -LiteralPath $licensePath) { $notices.Add($package); $notices.Add([IO.File]::ReadAllText($licensePath)) }
    }
    $notices.Add('AntdUI 2.4.20 - Copyright Tom - Apache-2.0')
    $notices.Add([IO.File]::ReadAllText((Join-Path $PSScriptRoot 'licenses\AntdUI-LICENSE.txt')))
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'THIRD-PARTY-NOTICES.txt'), [String]::Join("`r`n`r`n", $notices), [Text.UTF8Encoding]::new($false))

    Add-Type -AssemblyName System.Drawing
    $bitmap = [Drawing.Bitmap]::new(32, 32)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $graphics.Clear([Drawing.Color]::FromArgb(77,82,224))
    $pen = [Drawing.Pen]::new([Drawing.Color]::White, 2.6)
    $graphics.DrawArc($pen, 5, 5, 21, 21, 30, 135)
    $graphics.DrawArc($pen, 5, 5, 21, 21, 210, 135)
    $graphics.DrawLine($pen, 24, 4, 26, 11)
    $graphics.DrawLine($pen, 26, 11, 19, 11)
    $graphics.DrawLine($pen, 8, 28, 6, 21)
    $graphics.DrawLine($pen, 6, 21, 13, 21)
    $icon = [Drawing.Icon]::FromHandle($bitmap.GetHicon())
    $stream = [IO.File]::Create((Join-Path $PSScriptRoot 'app.ico'))
    try { $icon.Save($stream) } finally { $stream.Dispose(); $icon.Dispose(); $pen.Dispose(); $graphics.Dispose(); $bitmap.Dispose() }

    $compiler = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    & $compiler /nologo /target:winexe /platform:x64 /optimize+ /utf8output /win32icon:app.ico /win32manifest:app.manifest "/out:$Destination" /reference:System.dll /reference:System.Core.dll /reference:System.Net.Http.dll /reference:System.Drawing.dll /reference:System.Windows.Forms.dll /reference:System.Security.dll /reference:System.Web.Extensions.dll /reference:vendor\AntdUI\lib\net48\AntdUI.dll /resource:vendor\AntdUI\lib\net48\AntdUI.dll,AntdUI.dll /resource:node.exe.gz,node.exe.gz /resource:service.bundle.cjs,service.cjs /resource:THIRD-PARTY-NOTICES.txt,THIRD-PARTY-NOTICES.txt ProxyDesk.cs DesktopTheme.cs PortableFile.cs AppUpdate.cs AboutDialog.cs
    if ($LASTEXITCODE -ne 0) { throw 'Windows executable build failed' }
    Get-Item -LiteralPath $destination | Select-Object FullName,Length,LastWriteTime | Format-List
} finally { Pop-Location }
