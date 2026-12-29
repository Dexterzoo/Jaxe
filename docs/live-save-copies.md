# Play recovery and F10 controls

**Recovery** requires three valid player samples spaced at least one second apart and three distinct high-draw reports. If confirmation is absent, the saved recipe stays unchanged. A retry never trains recovery.

**Graphics profiles** now include Quality, Balanced, Performance and Latency. They set lighting, directional shadows, reflections, indirect lighting and volumetrics. Latency also turns off frame generation and motion blur. Environment overrides stay in force. Normal restart rules apply. Save a named preset first to keep personal choices.

**Live save copies** are available under Controls when launched with the standard profile list. Save first and wait for writes to finish. Choose a populated profile with “Play a copy” or restore the latest live snapshot. Wait for the new Play name, then reopen the load menu and load a slot. New containers use the working copy. Existing handles and pending updates keep their original destination. The current world and mounted local storage stay in place. A plain profile name still restarts.

**Portable save** exports the newest complete XGameSave versions for the active provider to a timestamped `.jaxesave` in the user's LocalAppData folder under `jaxe/portable`. Keep these files private. Restore selects the largest numeric timestamp. The format checks the service, account, title, size and digest before writing slots into a new profile. Only use trusted personal files. A check mark indicates export completion, an ellipsis means busy and a warning indicates failure.

The launcher lists the new working copy on its next start. Its active choice stays unchanged. Select the copy there to continue from it. Existing ZIP actions still restart and include local storage. Verify with disposable profiles first.
