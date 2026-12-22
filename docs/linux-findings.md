# Findings from the Linux build

The [native Linux build](https://github.com/JaxeMaster/Jaxe/tree/linux/linux) runs the same title code on Vulkan. This page lists what made its frames shorter and what that means for the Windows build. The full list, with everything that did not help and the measuring method, is in the [Linux findings](https://github.com/JaxeMaster/Jaxe/blob/linux/linux/FINDINGS.md).

All times are per frame on an RX 9070 XT with a Ryzen 7 9800X3D, over the launcher's benchmark lap at 1920x1080 with FSR 4 Native AA, Series X detail and no frame limit. The graphics card limited every one of these laps. Nothing here has been measured on Windows yet.

| Change on Linux | Saved | Windows build |
| --- | --- | --- |
| Buffers that nearly every draw reads now stay in video memory: the descriptor tables, the shader constants and the scene pools. The processor fills them, and the card used to fetch them from system memory over PCIe for each draw. | about 1.0 ms | Works this way already. The graphics heap has its buffer in video memory and `heapfeed.rs` keeps it current, with every **GPU uploads** setting. |
| RDNA 4 cards use every rewritten shader. None was slower than the original by more than 0.007 ms. | 0.39 ms | [`shaders/replace`](../shaders/replace/README.md) holds the Windows ones. Compare them shader by shader before leaving one off. |
| Compute work runs in sequence with the graphics work. A dispatch cost about 0.76 µs on a compute queue and 0.18 µs on the graphics queue, whatever its size. One pass alone sends 358 dispatches of a single group. | about 0.15 ms | Worth a test on RDNA 4: move the runs of small dispatches to the graphics queue. |
| Submissions no longer wait for set-up work that ran on the same queue. A barrier does the same job. | 0.12 ms | Nothing to do. The Windows queues only wait for each other. |

## Before moving a buffer to video memory

Find out who reads it. A read from video memory takes the processor about a microsecond. With the whole buffer pool on the card the title ran at 7 fps, because it reads some of those buffers back while it culls. Only the parts the processor never reads were moved. This also applies to the experimental direct switches in the [ReBAR guide](rebar.md#comparing-upload-paths).

## Measuring a small change

Two laps of the same build differ by half a frame per second or more, which hides anything below 0.2 ms. Switch the change on and off every 24 frames within one lap and compare neighboring blocks. That brings the error down to between 0.015 and 0.045 ms.

Other windows use the card too. A video on the second screen took 5 to 10% of it and cost up to 5% of the frame rate. Keep the same windows open and alternate between the builds.
