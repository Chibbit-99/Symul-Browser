# Run from an ordinary x64 Windows developer shell with separately approved signed inputs.
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string] $Payload,
  [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string] $Commit,
  [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string] $Version,
  [Parameter(Mandatory)][ValidatePattern('^[0-9A-F]{40}$')][string] $PublisherThumbprint,
  [Parameter(Mandatory)][string] $SignTool,
  [Parameter(Mandatory)][string] $ISCC,
  [Parameter(Mandatory)][string] $Output
)
$ErrorActionPreference = 'Stop'
$Payload = (Resolve-Path -LiteralPath $Payload).Path
foreach ($file in @('symul-launcher.exe', 'browser/SymulBrowser.exe', 'browser/SymulBrowser.dll', 'browser/chrome_elf.dll')) {
  $path = Join-Path $Payload $file
  # Verify the embedded signature directly, without a catalog search. Require a timestamp.
  $log = & $SignTool verify /pa /all /tw /v $path
  if ($LASTEXITCODE) { throw "Embedded signature verification failed: $file" }
  $signer = $log | Select-String 'SHA1 hash:\s*([0-9a-f]{40})' | Select-Object -First 1
  # SignTool lists chain certificates from the root to the leaf. Cross-check the
  # normal Authenticode selection and require the approved signer in this embedded chain.
  $signature = Get-AuthenticodeSignature -LiteralPath $path
  if (-not $signer -or $signature.Status -ne 'Valid' -or
      $signature.SignerCertificate.Thumbprint -cne $PublisherThumbprint -or
      ($log -join "`n") -notmatch "SHA1 hash:\s*$PublisherThumbprint\b") {
    throw "Unexpected publisher: $file"
  }
}
$managed = Join-Path $Payload 'browser/cef'
foreach ($file in @('catalog.cat', 'cef_version.json', 'Release/libcef.dll', 'Release/resources.pak')) {
  if (-not (Test-Path -LiteralPath (Join-Path $managed $file) -PathType Leaf)) {
    throw "Missing managed runtime file: $file"
  }
}
foreach ($file in @('Symul-LICENSE.txt', 'CEF-LICENSE.txt', 'RUST-DEPENDENCIES.txt')) {
  if (-not (Test-Path -LiteralPath (Join-Path $Payload "notices/$file") -PathType Leaf)) {
    throw "Missing notice: $file"
  }
}
& $ISCC "/DSymulPayload=$Payload" "/DSymulBuild=$Commit" "/DSymulVersion=$Version" "/O$Output" (Join-Path $PSScriptRoot 'Symul-Setup.iss')
if ($LASTEXITCODE) { throw 'The x64 per-user setup build failed' }
