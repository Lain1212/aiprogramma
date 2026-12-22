# Run from the repository root in PowerShell 7. Only the packaging host needs PowerShell.
[CmdletBinding()]
param(
    [string] $Exe = 'target/x86_64-pc-windows-msvc/release/local-pc-agent.exe',
    [string] $DriverZip,
    [string] $OutDir = 'artifacts'
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Assert-WindowsX64([string] $Path) {
    $stream = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($Path))
    try {
        if ($stream.ReadUInt16() -ne 0x5a4d) { throw "Missing MZ header in $Path" }
        $stream.BaseStream.Position = 0x3c
        $stream.BaseStream.Position = $stream.ReadUInt32()
        if ($stream.ReadUInt32() -ne 0x4550 -or $stream.ReadUInt16() -ne 0x8664) {
            throw "Expected a PE x86_64 executable in $Path"
        }
    }
    finally { $stream.Dispose() }
}

function Assert-ReleaseFile([string] $Path, [long] $Size, [string] $Hash) {
    if ((Get-Item -LiteralPath $Path).Length -ne $Size -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Hash) {
        throw "Release digest mismatch for $Path"
    }
}

$repo = Split-Path -Parent $PSScriptRoot
$release = Get-Content -LiteralPath "$repo/third_party/qwen/release.json" -Raw | ConvertFrom-Json
$version = $release.version
$fileName = "cua-driver-rs-$version-windows-x86_64-binary.zip"
$source = "https://github.com/QwenLM/open-computer-use/releases/download/cua-driver-rs-v$version/$fileName"
$Exe = (Resolve-Path -LiteralPath $Exe).Path
Assert-WindowsX64 $Exe
if ((Test-Path -LiteralPath $OutDir) -and (Get-ChildItem -LiteralPath $OutDir -Force)) {
    throw 'Supply a new or empty -OutDir to avoid overwriting a previous build.'
}

$root = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
$app = Join-Path $root 'LocalPC-Agent'
$runtime = (New-Item -ItemType Directory -Path "$app/Runtime/ComputerUse" -Force).FullName
$bundle = Join-Path $runtime $fileName
if ($DriverZip) {
    Copy-Item -LiteralPath $DriverZip -Destination $bundle
} else {
    Invoke-WebRequest -Uri $source -OutFile $bundle -MaximumRetryCount 2 -TimeoutSec 180
}
Assert-ReleaseFile $bundle $release.archive_bytes $release.archive_sha256

# Check the actual command, including the executable digest, before any probe.
$probe = (New-Item -ItemType Directory -Path "$root/verify").FullName
$driver = Join-Path $probe 'qwen-cua-driver.exe'
$archive = [System.IO.Compression.ZipFile]::OpenRead($bundle)
try {
    foreach ($part in 'LICENSE', 'LICENSE-CUA.txt', 'LICENSE-MPL-2.0.txt', 'NOTICE-NATIVE-RUNTIME.md') {
        if (!$archive.GetEntry($part)) { throw "Driver archive lacks $part" }
    }
    $entry = $archive.GetEntry('qwen-cua-driver.exe')
    if (!$entry -or $entry.Length -ne $release.exe_bytes) { throw 'Incorrect Qwen payload' }
    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $driver)
}
finally { $archive.Dispose() }

Assert-ReleaseFile $driver $release.exe_bytes $release.exe_sha256
Assert-WindowsX64 $driver
$signature = (Get-AuthenticodeSignature -LiteralPath $driver).Status
if ($signature -ne 'Valid' -and !($release.unsigned -and $signature -eq 'NotSigned')) {
    throw "Invalid Qwen Authenticode status $signature"
}
Copy-Item -LiteralPath $Exe -Destination "$app/LocalPC-Agent.exe"
Copy-Item -LiteralPath "$repo/README.md" -Destination $app
Copy-Item -LiteralPath "$repo/DESIGN.md" -Destination $app
$notices = (New-Item -ItemType Directory -Path "$app/third_party/qwen" -Force).FullName
foreach ($part in 'LICENSE','LICENSE-CUA.txt','LICENSE-MPL-2.0.txt','NOTICE','NOTICE-NATIVE-RUNTIME.md','README.md','release.json') {
    Copy-Item -LiteralPath "$repo/third_party/qwen/$part" -Destination $notices
}
if (Test-Path -LiteralPath "$repo/docs") {
    $docs = New-Item -ItemType Directory -Path "$app/docs"
    Get-ChildItem -LiteralPath "$repo/docs" -File -Filter '*.md' |
        Copy-Item -Destination $docs.FullName
}

$files = Get-ChildItem -LiteralPath $app -File -Recurse | Sort-Object FullName
$digests = [ordered]@{}
$lines = foreach ($file in $files) {
    if (!$file.Length) { throw "Empty package file $file" }
    $path = [System.IO.Path]::GetRelativePath($app, $file.FullName).Replace('\','/')
    $digests[$path] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$($digests[$path])  $path"
}
$lines | Set-Content -LiteralPath "$app/SHA256SUMS.txt" -Encoding utf8NoBOM
$digests['SHA256SUMS.txt'] = (Get-FileHash -LiteralPath "$app/SHA256SUMS.txt" -Algorithm SHA256).Hash
$name = 'LocalPC-Agent-windows-x64.zip'
$output = Join-Path $root $name
[System.IO.Compression.ZipFile]::CreateFromDirectory($app, $output, [System.IO.Compression.CompressionLevel]::Optimal, $true)

# Read back every entry. This catches missing or altered files in the delivered ZIP.
$check = [System.IO.Compression.ZipFile]::OpenRead($output)
try {
    foreach ($file in $digests.Keys) {
        $entry = $check.GetEntry("LocalPC-Agent/$file")
        if (!$entry) { throw "Missing packaged file $file" }
        $stream = $entry.Open()
        try {
            if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $digests[$file]) {
                throw "Corrupt packaged file $file"
            }
        }
        finally { $stream.Dispose() }
    }
}
finally { $check.Dispose() }
$hash = (Get-FileHash -LiteralPath $output -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $name" | Set-Content -LiteralPath "$output.sha256" -Encoding ascii
[PSCustomObject]@{
    Package = $output
    SHA256 = $hash
    DriverZip = $bundle
    DriverExe = $driver
    AppExe = Join-Path $app 'LocalPC-Agent.exe'
}
