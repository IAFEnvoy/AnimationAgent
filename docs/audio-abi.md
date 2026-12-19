# 音频解码 DLL

音频模块由 crates/modules/audio 独立构建。部署请参阅[模块清单](modules.md)。两版安装包均包含解码器。

## 拆分范围

- DLL 负责 Symphonia 探测、文件读取、解码和双声道采样转换。单声道复制到左右两个声道，多声道沿用原版的前两个声道。
- 主程序负责静音与口型分析、混音、音频设备、导出和缓存。每次调用同步传回 PCM 分块，主程序仍缓存整段已解码音频。没有新增 IPC 或逐采样跨模块调用。
- 首次需要音频时，以当前 EXE 同目录的绝对路径加载 DLL。Windows 依赖查找限定到系统目录。成功后模块留在进程中，需关闭程序后再更新。缺失或版本不符会返回错误，工程打包、估算等不需要解码的命令仍可运行。ABI 版本检查不验证文件来源，普通特效仍只使用现有 WGSL 接口。
- 编辑器和前台渲染器共用设备。音频回调只传递 PCM 数据。

## ABI 1

[共享 Rust 签名](../crates/app/src/audio/abi.rs) · [DLL 实现](../crates/app/src/audio/lib.rs) · [主程序加载与回调](../crates/app/src/engine/decoder.rs)

```c
#include <stdint.h>
#include <stddef.h>

typedef int32_t (*aa_emit)(void *context, const float *pcm,
                           size_t sample_count, uint32_t sample_rate);
uint32_t aa_audio_abi_version(void);
int32_t aa_audio_decode_v1(const uint16_t *path, size_t length,
                           aa_emit emit, void *context,
                           uint8_t *error, size_t capacity);
```

先确认版本为 1，再解析 v1 入口。路径按 UTF-16 码元计长，不含终止符。错误缓冲区由调用方提供，至少一个字节。返回值 0 表示成功，−1 表示参数错误，1 表示读取、解码或回调失败，2 表示捕获到内部 panic。正数失败时缓冲区包含以零结尾的错误消息，空间不足时截断。宿主使用有损 UTF-8 转换读取消息。遇到失败丢弃本次已接收的全部采样。

回调只在调用期间同步执行。sample_count 为左右交错的 float 总数，除以 2 得到帧数。回调返回 0 表示继续，非零表示停止。PCM 指针只在当前回调期间有效。宿主负责上下文、路径和错误缓冲区，DLL 负责临时 PCM。双方各自处理异常，禁止跨边界释放内存或展开调用栈。

## 验证

```powershell
cargo build --release --locked
target/release/animation-agent.exe audio-info examples/chimes.wav
target/release/animation-agent.exe export examples/stage.aaproj target/audio-check.mp4
```

示例 WAV 时长 5600 ms，含两段停顿。单元测试直接调用同一 C 入口，覆盖取消、空指针、播放暂停和恢复。两种安装包的 smoke.ps1 另测真实 DLL、中文路径、文件缺失和工作目录隔离。

仅拆分音频时的历史 Windows x64 Release 样本的单文件基线为 26,992,640 字节。拆分后 EXE 25,328,640 字节，DLL 1,986,560 字节，共 27,315,200 字节，增加 322,560 字节。数据不含编码器、示例和符号。分离的收益在于按需加载和模块边界，总大小受两侧运行时和公共代码重复影响。
