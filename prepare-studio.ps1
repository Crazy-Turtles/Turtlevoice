param([string]$Redist = $env:VCToolsRedistDir)
$ErrorActionPreference = "Stop"
$models = Join-Path $PSScriptRoot "target/models"
New-Item -ItemType Directory -Force -Path $models | Out-Null

function Save-VerifiedStudioAsset($Url, $Name, $Hash) {
    $path = Join-Path $models $Name
    if (!(Test-Path -LiteralPath $path)) {
        curl.exe -fL --retry 3 $Url -o $path
        if ($LASTEXITCODE -ne 0) { throw "Download failed for $Name" }
    }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $Hash) {
        throw "Unexpected digest for $Name"
    }
}
$deep = 'deep-filter-0.5.6-x86_64-pc-windows-msvc.exe'
Save-VerifiedStudioAsset "https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/$deep" $deep '75E11FA16445F560CB6B021521DDB89E89270D13B83089705D98776F58FD7915'
Save-VerifiedStudioAsset 'https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip' 'whisper-bin-x64.zip' 'ECCA07B277D943E9B9F4712856A144B857271A6B333104E511E1988E80DB582B'
Save-VerifiedStudioAsset 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny-q5_1.bin' 'ggml-tiny-q5_1.bin' '818710568DA3CA15689E31A743197B520007872FF9576237BDA97BD1B469C3D7'
Expand-Archive -LiteralPath "$models/whisper-bin-x64.zip" -DestinationPath "$models/whisper" -Force

if (!$Redist) {
    $Redist = (Get-ChildItem 'C:/Program Files*/Microsoft Visual Studio/*/*/VC/Redist/MSVC/*' -Directory | Where-Object { $_.Name -match '^14[.]' } | Sort-Object Name -Descending | Select-Object -First 1).FullName
}
if (!$Redist) {throw 'Specify the Visual C++ redistributable directory with -Redist'}
foreach ($dll in 'vcruntime140.dll','vcruntime140_1.dll','msvcp140.dll','vcomp140.dll') {
    $item = Get-Item "$Redist/x64/Microsoft.VC*.*/$dll" | Select-Object -First 1
    if (!$item) {throw "Missing x64 redistributable $dll"}
    Copy-Item -LiteralPath $item.FullName -Destination "$models/$dll" -Force
}
