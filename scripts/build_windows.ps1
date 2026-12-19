$ErrorActionPreference = "Stop"

cargo build --release
New-Item -ItemType Directory -Force -Path "dist\windows" | Out-Null
Copy-Item "target\release\apparea.exe" "dist\windows\apparea.exe" -Force
Write-Host "Built Windows release binary at dist\windows\apparea.exe"
