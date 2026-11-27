param(
    [string]$Repo = "notepad-rs",
    [string]$Token = $env:GH_TOKEN,
    [switch]$Private,
    [switch]$NoWait
)

$ErrorActionPreference = "Stop"
$api = "https://api.github.com"

if ([string]::IsNullOrWhiteSpace($Token)) {
    throw "缺少 GH_TOKEN。先执行: `$env:GH_TOKEN = 'ghp_xxx'（需要 repo + workflow 权限）"
}

$headers = @{
    Authorization          = "Bearer $Token"
    Accept                 = "application/vnd.github+json"
    "X-GitHub-Api-Version" = "2022-11-28"
}

function Api {
    param(
        [string]$Path,
        [string]$Method = "Get",
        $Payload = $null
    )
    $call = @{
        Uri         = "$api$Path"
        Headers     = $headers
        Method      = $Method
        ErrorAction = "Stop"
    }
    if ($null -ne $Payload) {
        $call.Body = ($Payload | ConvertTo-Json -Depth 5)
        $call.ContentType = "application/json"
    }
    Invoke-RestMethod @call
}

function Get-ArtifactZip {
    param([string]$Owner, [string]$Name, [string]$Url, [string]$OutFile)
    # 用 curl 而不是 Invoke-WebRequest：artifact 会 302 到预签名地址，
    # PowerShell 会把 Authorization 头一起带过去，S3 因此报 400。
    & curl.exe -sSL -H "Authorization: Bearer $Token" -o $OutFile $Url
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $OutFile)) {
        throw "下载 artifact 失败: $Name"
    }
}

Write-Host "==> 校验 token" -ForegroundColor Cyan
$me = Api "/user"
$owner = $me.login
Write-Host "    账号: $owner"

Write-Host "==> 确认仓库 $owner/$Repo" -ForegroundColor Cyan
$exists = $true
try { Api "/repos/$owner/$Repo" | Out-Null } catch { $exists = $false }
if (-not $exists) {
    Api "/user/repos" -Method Post -Payload @{
        name        = $Repo
        private     = [bool]$Private
        description = "Notepad-RS build (Rust + egui)"
    } | Out-Null
    Write-Host "    已创建"
    Start-Sleep -Seconds 2
}
else {
    Write-Host "    已存在"
}

Write-Host "==> 提交并推送" -ForegroundColor Cyan
if (-not (Test-Path ".git")) {
    git init -b main | Out-Null
    git config user.email "build@notepad-rs.local"
    git config user.name "notepad-rs builder"
}
git add -A | Out-Null
git commit -m "build: notepad-rs" --allow-empty | Out-Null
$sha = (git rev-parse HEAD).Trim()
$remote = "https://x-access-token:$Token@github.com/$owner/$Repo.git"
git push --force $remote "HEAD:refs/heads/main"
if ($LASTEXITCODE -ne 0) { throw "git push 失败（token 是否有 repo 写权限？）" }
Write-Host "    HEAD: $sha"

$actionsUrl = "https://github.com/$owner/$Repo/actions"

if ($NoWait) {
    Write-Host "已触发构建，未等待。查看: $actionsUrl" -ForegroundColor Yellow
    exit 0
}

Write-Host "==> 等待 GitHub Actions" -ForegroundColor Cyan
$run = $null
for ($i = 0; $i -lt 180; $i++) {
    Start-Sleep -Seconds 10
    $runs = @()
    try {
        $resp = Api "/repos/$owner/$Repo/actions/runs?head_sha=$sha"
        if ($resp.workflow_runs) { $runs = @($resp.workflow_runs) }
    }
    catch { }
    if ($runs.Count -gt 0) {
        $run = $runs[0]
        if ($run.status -eq "completed") { break }
        Write-Host ("    {0}" -f $run.status)
    }
    else {
        Write-Host "    等待 workflow 注册…"
    }
}

if ($null -eq $run -or $run.status -ne "completed") {
    throw "构建没有在超时内完成，去 $actionsUrl 看看"
}

Write-Host "==> 结论: $($run.conclusion)" -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path "dist" | Out-Null

$arts = @()
$resp = Api "/repos/$owner/$Repo/actions/runs/$($run.id)/artifacts"
if ($resp.artifacts) { $arts = @($resp.artifacts) }

function Find-Artifact([string]$name) {
    $arts | Where-Object { $_.name -eq $name } | Select-Object -First 1
}

if ($run.conclusion -ne "success") {
    $logArt = Find-Artifact "build-log"
    if ($logArt) {
        $zip = "dist\build-log.zip"
        Get-ArtifactZip -Owner $owner -Name "build-log" -Url $logArt.archive_download_url -OutFile $zip
        Expand-Archive -Path $zip -DestinationPath "dist\log" -Force
        Write-Host ""
        Write-Host "---- 编译输出（最后 80 行）----" -ForegroundColor Yellow
        Get-Content "dist\log\build.log" -Tail 80
    }
    throw "编译失败，完整日志见 $($run.html_url)"
}

$exeArt = Find-Artifact "notepad-rs-windows-x64"
if (-not $exeArt) { throw "没找到 exe artifact" }
$zip = "dist\exe.zip"
Get-ArtifactZip -Owner $owner -Name "notepad-rs-windows-x64" -Url $exeArt.archive_download_url -OutFile $zip
Expand-Archive -Path $zip -DestinationPath "dist" -Force
Remove-Item $zip -Force

$exe = Join-Path (Get-Location) "dist\notepad-rs.exe"
if (-not (Test-Path $exe)) { throw "解压后没有找到 notepad-rs.exe" }

$sizeMb = (Get-Item $exe).Length / 1MB
Write-Host ""
Write-Host "构建成功: $exe" -ForegroundColor Green
Write-Host ("大小: {0:N1} MB" -f $sizeMb)
Write-Host "双击即可运行。"
