$ErrorActionPreference = "Stop"

if ($args.Count -gt 0) {
    cargo run -p zefirdb_sim -- @args
}
else {
    Write-Host "Running zefirdb_sim in infinite loop..."
    while ($true) {
        cargo run -p zefirdb_sim
    }
}