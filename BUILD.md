# Notepad-RS —— 云端一键构建

本机不安装 Rust 工具链。这个脚本把源码推到你的 GitHub 仓库，
由 GitHub Actions（windows-latest）编译，再把 exe 拉回 `dist\`。

## 用法

```powershell
# 1) 准备一个 GitHub PAT（classic 勾 repo + workflow，或 fine-grained 勾
#    Administration: Read and write / Contents: Read and write / Actions: Read and write）
$env:GH_TOKEN = "ghp_xxxxxxxxxxxx"

# 2) 在 notepad-rs 目录里跑
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1

# 可选参数
#   -Repo my-editor      仓库名，默认 notepad-rs
#   -Private             建私有仓库（默认公开，私有更安全）
#   -NoWait              只触发不等待
```

产物：`dist\notepad-rs.exe`（单文件，双击即用）。

脚本做的事：
1. 用 token 读 `/user` 拿到账号名
2. 仓库不存在就创建
3. `git push --force` 到该仓库的 main 分支（这是个一次性构建仓库，强制推送是安全的）
4. 轮询 `actions/runs?head_sha=<sha>` 直到构建结束
5. 成功 → 下载 `notepad-rs-windows-x64` artifact 并解压
6. 失败 → 下载 `build-log` artifact 并把编译错误打印出来

token 只作为命令行参数/请求头使用，不写进 `.git/config`、不落盘。
用完请到 GitHub Settings → Developer settings 吊销它。
