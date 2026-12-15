# InkPop 更新记录 / Changelog

## v148 · 2026-12-15

- Camera Raw 的胶片库改为微调下方的两列照片缩略图，六组可独立折叠。直方图下新增置顶收藏栏，清空搜索会恢复原分组状态。侧栏把色彩空间和 LUT 移到末尾，预设改用书签图标。
- 按住 Alt 拖动智能滤镜条目或「智能滤镜」标题，可以把单条滤镜或整组复制到同一文档的另一智能对象。复制会追加至目标的现有滤镜，支持单步撤销。
- Camera Raw now shows two columns of photo thumbnails under the fine-tuning controls. Six groups fold independently, favorites sit below the histogram, and clearing a search restores the prior group state. Color Spaces and LUT move to the end of the sidebar, and Presets gets a bookmark icon.
- Alt-drag a Smart Filter or its stack header onto another Smart Object in the same document to append a copy of the filter or stack, with one-step undo.

## v147 · 2026-12-15

- Camera Raw 的九个编辑分组和蒙版调整改用独立图标、整行可点击标题与右侧折叠箭头。
- Nine Camera Raw edit groups and mask adjustments now have distinct icons, full-width clickable headers, and disclosure arrows.

## v146 · 2026-12-15

- 固定比例的矩形和椭圆选区触及画布边缘时等比收住。胶片和工具预设悬停时显示空心星，收藏后实心星常亮并跨重启保留。
- Camera Raw 光学新增胶片红晕、镜头柔光、横向拉丝，以及半径和亮部阈值。三项效果可叠加，默认关闭。
- Fixed-ratio rectangular and elliptical marquees retain their aspect ratio at canvas edges. Film and tool presets reveal an outline star on hover, and saved stars persist across restarts.
- Camera Raw Optics adds film halation, lens bloom, and horizontal streaks, with radius and highlight threshold controls. These effects can be combined and are off by default.

## v145 · 2026-12-15

- 原生、嵌入、右键和面板菜单、下拉选项等统一使用加减速高亮。快速扫过和反向移动时，行高亮持续跟随指针。
- Native, embedded, context, and panel menus and dropdowns share eased highlight motion that follows rapid pointer movement and direction changes.

## v144 · 2026-12-14

- 胶片模拟新增明暗强度、色彩强度、褪色、冷暖及高光柔化。微调区可收起、重置和保存为预设。菜单相邻行新增连续高亮过渡。
- Film simulation adds tone and color strength, fade, warmth, and highlight softening, with collapsible controls, reset, and preset support. Menu highlights animate between adjacent rows.

## v143 · 2026-12-14

- 新置入图像默认直接应用。「首选项 → 常规 → 置入后进入自由变换」可以恢复逐张确认。连续切换菜单时沿用淡入进度，并改善浮动面板移动调度。
- Placed images are committed immediately by default. Preferences → General can restore Free Transform after placing. Menu transitions carry their progress across switches, and floating panel movement scheduling is improved.

## v142 · 2026-12-14

- 按住 Alt 拖动像素蒙版缩略图，可将蒙版复制到另一图层并一键撤销。已有像素蒙版和锁定目标受保护；右键菜单按所点蒙版的真实状态显示「启用」或「禁用」。
- Alt-drag a pixel mask thumbnail to copy it to another layer with one-step undo. Existing target masks and locked targets are protected, and the context menu offers Enable or Disable based on the clicked mask.

## v141 · 2026-12-14

- 减少大图合成、智能对象、HDR、图层自动混合和堆栈、Camera Raw 预览、补全、描边、文字、RAW 处理、PNG 编码及分带导入的内存复制或分配。补齐一批韩语界面词条。
- Reduced copying or allocation across large-image compositing, Smart Objects, HDR, layer blending and stacks, Camera Raw previews, fill, strokes, text, RAW processing, PNG encoding, and strip-based imports. Added missing Korean UI translations.

## v140 · 2026-12-11

- 为 Camera Raw 增加独立胶片模拟入口，离线提供 Fotufilm 全部 47 款色彩和色调配置，并支持分类搜索、强度调节及预设。既有 Velvia 50、Provia 100F 预设继续可用。
- Camera Raw gets a dedicated Film Simulation tab with all 47 offline Fotufilm color and tone profiles, searchable categories, strength controls, and presets. Existing Velvia 50 and Provia 100F presets remain usable.

## v139 · 2026-12-11

- 右侧面板图标恢复本地化悬停名称，收纳的浮动组显示实际选中的标签。Camera Raw 加入首批 Fotufilm 配置 Velvia 50 和 Provia 100F。
- Sidebar icons show localized tooltips again and collapsed floating groups display their active tab. Camera Raw adds the first two Fotufilm profiles, Velvia 50 and Provia 100F.

## v138 · 2026-12-11

- Camera Raw 光学增添红蓝径向色差，中心可向内或向外扭曲并固定画面四边。旧非零参数在重新渲染时使用新版效果。
- Camera Raw Optics adds red/blue radial chromatic aberration and inward or outward center distortion with fixed edges. Older nonzero settings use the updated effects when re-rendered.

## v137 · 2026-12-11

- Camera Raw 加入镜头模糊和光学调整。支持点选焦点、焦点范围、模糊量、三种散景形状、高光增强、手动扭曲、晕影及胶片色彩偏移。修复半透明图像局部精细预览的重复叠绘。
- Camera Raw adds Lens Blur and Optics controls for click-to-set focus, focus range, blur amount, three bokeh shapes, highlight boost, manual distortion, vignette, and film color shift. Fixed overlapping previews on translucent images during detail refinement.

## v136 · 2026-12-10

- 多选图层后可用「快速导出为 PNG」一次选择文件夹，每个图层独立输出透明 PNG，同名文件自动避让。从 PNG 或 JPG 编辑后首次另存 PSD 时，Windows 优先打开源图目录。
- Quick Export as PNG writes each selected layer to a separate transparent file after one folder selection, with collision-safe naming. On Windows, saving an edited PNG or JPEG as PSD starts in the source image's folder when available.

## v135 · 2026-12-09

- 并行计算大型笔尖并优化普通 RGBA8 笔触合成，改善大画布上的大尺寸画笔响应。主菜单、右键菜单、工具弹层和标签加入按时间推进的过渡，缩短浮动画布拖动和缩放的后备重绘间隔。
- Parallelized large brush tips and streamlined ordinary RGBA8 stroke compositing for better large-brush responsiveness. Added timed transitions to menus, tool popups, and tabs, and shortened the fallback redraw interval for floating canvas movement and resizing.

## v134 · 2026-12-09

- 叠在图层样式窗口上的拾色器加上双层阴影。首页最近文件预览会跳过已经找不到的文件，文件恢复后可重新显示。
- Added a two-layer shadow to the Color Picker when it overlays Layer Style. The home screen skips missing files in recent previews and shows them again when restored.

## v133 · 2026-12-09

- 简体中文界面优先显示字体自己的本地化家族名，可用中文字样或英文原名检索。属性面板在内容无需滚动时立即隐藏滑块，减少切换图层时的闪动。
- The Simplified Chinese font picker displays localized family names and searches both localized and original names. The Properties scrollbar hides immediately when the selected layer's contents fit.

## v132 · 2026-12-09

- 浮动面板可收纳到右侧图标栏并恢复其位置、尺寸和活动标签。Windows 纳入系统与当前用户字体，字号支持预设和小数输入。图层可拖到列表顶部，插入位置以横线标示。
- Floating panels can collapse into the right sidebar and restore their position, size, and active tab. Windows discovers system and per-user fonts. Font size accepts presets or decimals, and layers can be dropped above the first row with an insertion guide.

## v131 · 2026-12-07

- 改进画布边缘的框选与套索精度，矩形和椭圆选框使用左上尖端指示起点。首页最近文件改用等比居中裁切的方形预览。智能参考线等视图开关在重启后保留，并改善多个窗口共用设置时的布局保存。
- Improved marquee and lasso selection at canvas edges and added a top-left cursor tip for rectangular and elliptical selections. Recent files use centered square previews. Smart Guides and related view settings persist across restarts, and layout saving handles multiple windows sharing settings more reliably.

## v130 · 2026-12-04

- 工具选项及图层面板的百分比字段可展开滑条。多边形套索支持用 Ctrl 闭合选区。
- Percentage fields in tool options and the Layers panel get dropdown sliders. The Polygonal Lasso supports closing selections with Ctrl.

## v129 · 2026-12-04

- 精修 Studio 浅色和深色主题，统一工具、文档标签、侧栏、图层的选中状态及输入焦点边界，并调整文档阴影和边缘。
- Refined the light and dark Studio themes with consistent selection and focus states and updated document shadows and borders.

## v128 · 2026-12-03

- 加快大型 RGB8 PSD 的打开与保存，在大文件样本上验证了输出字节与原实现一致。
- Faster loading and saving of large RGB8 PSDs, with identical output bytes on the large test samples.

## v127 · 2026-12-03

- 缩紧图层行和颜色标签间距。液化增加缩放、100% 和适合窗口按钮，向前变形在笔触边缘逐渐衰减。修复三角形色轮与前景色块的色彩显示偏差。
- More compact layer rows and color tags. Liquify gains zoom, 100%, and fit-to-window controls with smoother Forward Warp falloff. Fixed a color mismatch between the triangular color wheel and foreground swatch.

## v126 · 2026-12-02

- 合并的浮动画布组可以直接拖出单个文档标签，独立窗口可再合并回去。
- Drag a document tab out of a grouped floating canvas into its own window and rejoin it when needed.

## v125 · 2026-11-30
- 在属性或图层面板操作后，把指针移回主画布或浮动画布，即可继续使用画笔、移动、不透明度和空格平移等快捷键，无需先点击画布。
- Canvas shortcuts resume when the pointer returns from a panel to the main or floating canvas.

## v124 · 2026-11-30
- 浮动面板可折叠成图标，拖住图标边缘也能移动，单击可恢复展开。
- 画笔选择器增加齿轮菜单，支持通过右键管理画笔和分组，以及导入、导出画笔组。
- Camera Raw 支持在当前会话中逐步撤销和重做调整，并改进蒙版侧栏在窄窗口中的排版。
- Floating panels collapse to draggable icons. Manage brushes and groups from the picker, import or export groups, and undo or redo individual Camera Raw adjustments.

## v123 · 2026-11-30
- 涂抹和普通橡皮擦的工具预设也可以加星，与画笔、混合画笔预设共用收藏夹。重启后保留自己的收藏。
- Smudge and Eraser presets join Brush and Mixer Brush presets in Favorites.

## v122 · 2026-11-30
- 画笔和混合画笔工具预设新增星标。可从右侧收藏夹直接切换预设，也可将收藏夹拖出并收起为小图标。
- Star Brush and Mixer Brush presets and recall them from the docked or floating Favorites panel.

[下载 Windows 便携版 / Download for Windows](https://github.com/Mummy1fei/InkPop/releases/tag/v2.0-v148)
