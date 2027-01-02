# ADR 0052 · Windows offline startup and DX12 recovery

The first public Windows package required VCRUNTIME140.dll. In Windows Sandbox, after providing that DLL, DX12 failed to configure the initial composition surface. HWND presentation started and editing worked.

Build the executable with static CRT for the explicit x64 MSVC target. Keep host build scripts and procedural macros on their usual runtime. Inspect the final executable with dumpbin during packaging. Optional codecs and ONNX Runtime have separate requirements.

The GUI process handles a main-thread surface configuration panic only before the first rendered frame. A new process avoids reusing invalid GPU state and receives the original arguments plus an explicit HWND presentation override. An explicit override disables retries. The fallback requests native rounded corners where supported. Both paths use the same GPU renderer and color pipeline.

A local startup log and native dialog allow diagnosis without a console. The log may contain paths and is never uploaded automatically. Check the error pattern when upgrading wgpu. A Windows Sandbox smoke test should cover opening a photo, editing and export without installing any runtime.
