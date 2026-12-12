use super::*;

/// 片元着色器 instance flags：下划线 / 删除线 / 彩色字形 / 无背景。
const GPU_FLAG_UNDERLINE: u32 = 1;
const GPU_FLAG_STRIKEOUT: u32 = 2;
const GPU_FLAG_COLOR_GLYPH: u32 = 4;
const GPU_FLAG_NO_BACKGROUND: u32 = 8;

pub(super) fn cached_pane_slot_index(draw_index: usize) -> Option<usize> {
    (draw_index < MAX_CACHED_PANE_DRAW_SLOTS).then_some(draw_index)
}

struct CachedPaneDrawSlot {
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: wgpu::BufferAddress,
    instance_count: u32,
    content_signature: Option<PaneContentSignature>,
    /// 实例缓冲对应的几何/字体纪元；冻结复用时必须一致，否则按新布局重建。
    layout_key: Option<PaneLayoutKey>,
}

/// 与终端内容无关、但会改变实例坐标/字形的渲染纪元。
#[derive(Copy, Clone, PartialEq, Eq)]
struct PaneLayoutKey {
    pane: [u32; 8],
    cell: [u32; 2],
    style_revision: u64,
}

enum PreparedPaneResources {
    Cached(usize),
    Transient {
        bind_group: wgpu::BindGroup,
        instance_buffer: wgpu::Buffer,
        _uniform_buffer: wgpu::Buffer,
    },
}

struct PreparedPaneDraw {
    rect: ClampedPaneRenderRect,
    instance_count: u32,
    resources: PreparedPaneResources,
}

pub struct Renderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: GlyphAtlas,
    atlas_texture: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    cached_pane_slots: Vec<CachedPaneDrawSlot>,
    prepared_pane_draws: Vec<PreparedPaneDraw>,
    next_pane_slot: usize,
    palette: TerminalPalette,
    style_revision: u64,
    pub viewport_x: f32,
    pub viewport_y: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
}

fn new_font_system() -> FontSystem {
    let mut font_system = FontSystem::new();
    if !crate::font_support::database_has_known_cjk_family(font_system.db()) {
        if let Some(path) = crate::font_support::find_cjk_font() {
            match font_system.db_mut().load_font_file(&path) {
                Ok(()) => log::debug!("为终端回退加载 CJK 字体：{}", path.display()),
                Err(error) => log::debug!("加载终端 CJK 回退字体失败 {}: {error}", path.display()),
            }
        }
    }
    font_system
}

impl Renderer {
    pub fn new(gpu: &GpuState) -> Self {
        let mut font_system = new_font_system();
        let mut swash_cache = SwashCache::new();
        let mut atlas = GlyphAtlas::new(&mut font_system, &mut swash_cache, BOOTSTRAP_FONT_SIZE);

        let atlas_texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Glyph Atlas"),
            size: wgpu::Extent3d {
                width: atlas.atlas_width,
                height: atlas.atlas_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas.atlas_width * 4),
                rows_per_image: Some(atlas.atlas_height),
            },
            wgpu::Extent3d {
                width: atlas.atlas_width,
                height: atlas.atlas_height,
                depth_or_array_layers: 1,
            },
        );
        // 初始整图上传已包含预填充 ASCII，清掉脏行标记。
        atlas.take_dirty_rows();
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("bind_group_layout"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                multisampled: false,
                                view_dimension: wgpu::TextureViewDimension::D2,
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });

        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Shader"),
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });

        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Pipeline Layout"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CellInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 8,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 4,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 40,
                    shader_location: 5,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 48,
                    shader_location: 6,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 64,
                    shader_location: 7,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 80,
                    shader_location: 8,
                    format: wgpu::VertexFormat::Uint32,
                },
            ],
        };

        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Render Pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[instance_layout],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: gpu.config.format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        let palette = TerminalPalette::from_theme(
            crate::themes::theme_by_name(crate::settings::DEFAULT_TERMINAL_COLOR_SCHEME)
                .expect("default terminal theme must exist"),
        );

        Self {
            font_system,
            swash_cache,
            atlas,
            atlas_texture,
            atlas_view,
            pipeline,
            bind_group_layout,
            sampler,
            cached_pane_slots: Vec::new(),
            prepared_pane_draws: Vec::new(),
            next_pane_slot: 0,
            palette,
            style_revision: 1,
            viewport_x: 0.0,
            viewport_y: 0.0,
            viewport_width: gpu.width as f32,
            viewport_height: gpu.height as f32,
        }
    }

    pub fn set_theme(&mut self, theme: &crate::themes::TerminalTheme) {
        self.palette = TerminalPalette::from_theme(theme);
        self.style_revision = self.style_revision.wrapping_add(1).max(1);
    }

    /// Return the installed fixed-width font families reported by the same
    /// database used for terminal shaping. Keeping discovery here avoids a
    /// second platform-specific font scan just for the settings page.
    pub fn monospace_font_families(&self) -> Vec<String> {
        let mut families = std::collections::BTreeSet::new();
        for face in self.font_system.db().faces().filter(|face| face.monospaced) {
            if let Some((family, _language)) = face.families.first() {
                let family = family.trim();
                if !family.is_empty() {
                    families.insert(family.to_string());
                }
            }
        }
        families.into_iter().collect()
    }

    /// 实时切换字体：重建 CPU 字体状态并清空 atlas（同尺寸纹理原地覆盖），不重建 pipeline/主题。
    pub fn set_font(&mut self, gpu: &GpuState, family: &str, size: f32) {
        self.font_system = new_font_system();
        self.swash_cache = SwashCache::new();
        self.atlas.reset(&mut self.font_system, family, size);
        // 立即上传已清零的 atlas，避免切换后一帧残留旧字形
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &self.atlas.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.atlas.atlas_width * 4),
                rows_per_image: Some(self.atlas.atlas_height),
            },
            wgpu::Extent3d {
                width: self.atlas.atlas_width,
                height: self.atlas.atlas_height,
                depth_or_array_layers: 1,
            },
        );
        self.atlas.take_dirty_rows();
        self.style_revision = self.style_revision.wrapping_add(1).max(1);
    }

    pub fn palette(&self) -> &TerminalPalette {
        &self.palette
    }

    pub fn set_viewport(&mut self, x: f32, y: f32, width: f32, height: f32, _gpu: &GpuState) {
        self.viewport_x = x;
        self.viewport_y = y;
        self.viewport_width = width;
        self.viewport_height = height;
    }

    pub fn calculate_grid_size(&self) -> (u16, u16) {
        self.calculate_grid_size_for_rect(PaneRenderRect::new(
            self.viewport_x,
            self.viewport_y,
            self.viewport_width,
            self.viewport_height,
        ))
    }

    /// Calculate the terminal grid for a pane without mutating renderer state.
    pub fn calculate_grid_size_for_rect(&self, rect: PaneRenderRect) -> (u16, u16) {
        let cols = (rect.width.max(0.0) / self.atlas.cell_width).floor() as u16;
        // 减 1 行安全余量：字形 bearing 可能超出 cell 底部边界
        let rows =
            ((rect.height.max(0.0) / self.atlas.cell_height).floor() as u16).saturating_sub(1);
        (cols.max(1), rows.max(1))
    }

    pub fn cell_size(&self) -> (f32, f32) {
        (self.atlas.cell_width, self.atlas.cell_height)
    }

    pub fn viewport_rect(&self) -> egui::Rect {
        egui::Rect::from_min_size(
            egui::pos2(self.viewport_x, self.viewport_y),
            egui::vec2(self.viewport_width, self.viewport_height),
        )
    }

    pub fn cursor_screen_rect(&self, terminal: &TerminalState) -> Option<egui::Rect> {
        let term = terminal.term()?;
        let point = term.grid().cursor.point;
        let display_offset = term.grid().display_offset() as i32;
        cursor_screen_rect_for_viewport(
            self.viewport_x,
            self.viewport_y,
            self.atlas.cell_width,
            self.atlas.cell_height,
            self.viewport_height,
            point.line.0,
            point.column.0,
            display_offset,
        )
    }

    fn color_to_f32(
        &self,
        colors: &alacritty_terminal::term::color::Colors,
        c: alacritty_terminal::vte::ansi::Color,
        default: [u8; 4],
    ) -> [f32; 4] {
        use alacritty_terminal::vte::ansi::Color as AC;
        let rgba = match c {
            AC::Spec(rgb) => [rgb.r, rgb.g, rgb.b, 255],
            AC::Named(named) => {
                if let Some(rgb) = colors[named] {
                    [rgb.r, rgb.g, rgb.b, 255]
                } else {
                    let idx = named as usize;
                    if idx < 16 {
                        self.palette.ansi[idx]
                    } else {
                        default
                    }
                }
            }
            AC::Indexed(idx) => {
                if let Some(rgb) = colors[idx as usize] {
                    [rgb.r, rgb.g, rgb.b, 255]
                } else if (idx as usize) < 16 {
                    self.palette.ansi[idx as usize]
                } else if idx < 232 {
                    let i = idx - 16;
                    [(i / 36) * 51, ((i % 36) / 6) * 51, (i % 6) * 51, 255]
                } else {
                    let v = 8 + (idx - 232) * 10;
                    [v, v, v, 255]
                }
            }
        };
        [
            rgba[0] as f32 / 255.0,
            rgba[1] as f32 / 255.0,
            rgba[2] as f32 / 255.0,
            rgba[3] as f32 / 255.0,
        ]
    }

    pub fn is_selected(
        col: usize,
        line: i32,
        is_wide: bool,
        selection: Option<SelectionRange>,
    ) -> bool {
        let Some(selection) = selection else {
            return false;
        };
        let point = alacritty_terminal::index::Point::new(
            alacritty_terminal::index::Line(line),
            alacritty_terminal::index::Column(col),
        );
        selection.contains(point)
            || (is_wide
                && selection.contains(alacritty_terminal::index::Point::new(
                    point.line,
                    point.column + 1,
                )))
    }

    pub fn is_mouse_mode(terminal: &TerminalState) -> bool {
        if let Some(t) = terminal.term() {
            let mode = *t.mode();
            use alacritty_terminal::term::TermMode;
            mode.intersects(TermMode::MOUSE_MODE)
        } else {
            false
        }
    }

    /// Subdued amber for non-current matches; terminal text remains readable.
    const SEARCH_MATCH_BG: [f32; 4] = [0.30, 0.23, 0.03, 1.0];
    /// The current result deliberately uses a different hue and strong contrast.
    const SEARCH_CURRENT_BG: [f32; 4] = [0.00, 0.83, 1.00, 1.0];
    const SEARCH_CURRENT_FG: [f32; 4] = [0.02, 0.05, 0.07, 1.0];

    /// Render a single terminal grid into the current frame's encoder.
    ///
    /// 该兼容入口固定 `freeze = false`，不参与终端输出合并；生产主渲染路径
    /// （`App::do_render`）按 `pending_terminal_redraw` 决定是否冻结。
    ///
    /// `search_highlights`: when `None`, search highlighting is skipped (legacy path).
    /// Selection strictly overrides search backgrounds.
    pub fn render_to_pass(
        &mut self,
        gpu: &GpuState,
        view: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
        terminal: &TerminalState,
        cursor_visible: bool,
        selection: Option<SelectionRange>,
        search_highlights: Option<SearchHighlights<'_>>,
    ) {
        self.begin_pane_frame();
        self.prepare_pane_draw(
            gpu,
            "single-pane",
            PaneRenderRect::new(
                self.viewport_x,
                self.viewport_y,
                self.viewport_width,
                self.viewport_height,
            ),
            terminal,
            cursor_visible,
            selection,
            search_highlights,
            false,
        );
        self.render_prepared_panes(gpu, view, encoder);
    }

    /// Discard the previous frame's prepared draws while retaining bounded GPU
    /// buffers for reuse.
    pub fn begin_pane_frame(&mut self) {
        self.prepared_pane_draws.clear();
        self.next_pane_slot = 0;
    }

    /// Compatibility wrapper for callers that render a single pane.
    ///
    /// 同样固定 `freeze = false`；终端输出合并只在生产主渲染路径启用。
    pub fn render_pane_to_pass(
        &mut self,
        gpu: &GpuState,
        view: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
        pane: PaneRenderRect,
        terminal: &TerminalState,
        cursor_visible: bool,
        selection: Option<SelectionRange>,
        search_highlights: Option<SearchHighlights<'_>>,
    ) {
        self.begin_pane_frame();
        self.prepare_pane_draw(
            gpu,
            "single-pane",
            pane,
            terminal,
            cursor_visible,
            selection,
            search_highlights,
            false,
        );
        self.render_prepared_panes(gpu, view, encoder);
    }

    /// Build and upload one pane's instances without opening a render pass.
    ///
    /// The first [`MAX_CACHED_PANE_DRAW_SLOTS`] draws reuse one stable uniform,
    /// bind group, and grow-only instance buffer each. Extremely large layouts
    /// fall back to frame-scoped transient resources instead of growing the
    /// persistent cache without bound.
    pub fn prepare_pane_draw(
        &mut self,
        gpu: &GpuState,
        pane_key: &str,
        pane: PaneRenderRect,
        terminal: &TerminalState,
        cursor_visible: bool,
        selection: Option<SelectionRange>,
        search_highlights: Option<SearchHighlights<'_>>,
        freeze: bool,
    ) {
        let pane = match clamp_pane_render_rect(pane, gpu.width, gpu.height) {
            Some(pane) => pane,
            None => return,
        };
        let draw_index = self.next_pane_slot;
        self.next_pane_slot = self.next_pane_slot.saturating_add(1);
        let slot_index = cached_pane_slot_index(draw_index);
        let signature = PaneContentSignature {
            pane_key: pane_key.to_owned(),
            terminal_revision: terminal.render_revision(),
            style_revision: self.style_revision,
            cursor_visible,
            selection,
            search_fingerprint: search_highlights_fingerprint(search_highlights),
        };
        let uniforms = Uniforms {
            surface_size: [gpu.width as f32, gpu.height as f32],
            atlas_size: [
                self.atlas.atlas_width as f32,
                self.atlas.atlas_height as f32,
            ],
            pane_origin: [pane.pane_x, pane.pane_y],
            _padding: [0.0; 2],
        };
        let layout_key = PaneLayoutKey {
            pane: [
                pane.pane_x.to_bits(),
                pane.pane_y.to_bits(),
                pane.pane_width.to_bits(),
                pane.pane_height.to_bits(),
                pane.scissor_x,
                pane.scissor_y,
                pane.scissor_width,
                pane.scissor_height,
            ],
            cell: [
                self.atlas.cell_width.to_bits(),
                self.atlas.cell_height.to_bits(),
            ],
            style_revision: self.style_revision,
        };
        if freeze {
            // 终端输出合并窗口内复用上一帧完整的 pane 内容，避免把
            // “清行 + 分段重写”的中间态画到屏幕上；窗口结束后再按最新
            // 内容与签名重建实例。
            if let Some(slot_index) = slot_index {
                if let Some(slot) = self.cached_pane_slots.get(slot_index) {
                    let same_pane = slot
                        .content_signature
                        .as_ref()
                        .is_some_and(|cached| cached.pane_key.as_str() == pane_key);
                    if same_pane && slot.layout_key == Some(layout_key) {
                        gpu.queue.write_buffer(
                            &slot.uniform_buffer,
                            0,
                            bytemuck::bytes_of(&uniforms),
                        );
                        if slot.instance_count > 0 {
                            self.prepared_pane_draws.push(PreparedPaneDraw {
                                rect: pane,
                                instance_count: slot.instance_count,
                                resources: PreparedPaneResources::Cached(slot_index),
                            });
                        }
                        return;
                    }
                }
            }
        }
        if let Some(slot_index) = slot_index {
            if let Some(slot) = self.cached_pane_slots.get(slot_index) {
                if slot.content_signature.as_ref() == Some(&signature) {
                    gpu.queue
                        .write_buffer(&slot.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
                    if slot.instance_count > 0 {
                        self.prepared_pane_draws.push(PreparedPaneDraw {
                            rect: pane,
                            instance_count: slot.instance_count,
                            resources: PreparedPaneResources::Cached(slot_index),
                        });
                    }
                    return;
                }
            }
        }
        let term = match terminal.term() {
            Some(t) => t,
            None => return,
        };

        let content = term.renderable_content();
        let cw = self.atlas.cell_width;
        let ch = self.atlas.cell_height;
        // Cell positions stay pane-local; the uniform supplies the pane origin.
        let offset_x = 0.0f32;
        let bg_default_f = [
            self.palette.background[0] as f32 / 255.0,
            self.palette.background[1] as f32 / 255.0,
            self.palette.background[2] as f32 / 255.0,
            1.0,
        ];

        let mut instances: Vec<CellInstance> = Vec::with_capacity(8192);
        // 超出单元格的字形单独收集，最后绘制，避免被相邻单元格的背景/文字覆盖。
        let mut overlay_glyphs: Vec<CellInstance> = Vec::with_capacity(32);
        let cursor = content.cursor;
        let display_offset = term.grid().display_offset() as i32;

        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::term::cell::Flags as CellFlags;
        use alacritty_terminal::vte::ansi::CursorShape;

        let screen_lines = term.grid().screen_lines() as i32;
        let cursor_viewport_line = cursor.point.line.0 + display_offset;
        let show_cursor = cursor_visible
            && cursor.shape != CursorShape::Hidden
            && cursor_viewport_line >= 0
            && cursor_viewport_line < screen_lines;
        let is_block_cursor = show_cursor && cursor.shape == CursorShape::Block;
        let mut block_cursor_drawn = false;
        let mut cursor_cell_w = cw;

        let contrasting_cursor_fg = |cursor_bg: [f32; 4]| -> [f32; 4] {
            let lum = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let cursor_lum = lum(cursor_bg);
            let bg_lum = lum(bg_default_f);
            if (cursor_lum - bg_lum).abs() >= 0.35 {
                bg_default_f
            } else if cursor_lum > 0.5 {
                [0.05, 0.05, 0.05, 1.0]
            } else {
                [0.98, 0.98, 0.98, 1.0]
            }
        };

        for indexed in content.display_iter {
            let cell = &indexed.cell;
            let col_idx = indexed.point.column.0;
            // Absolute grid line for search classification (scrollback-aware).
            let abs_line = indexed.point.line.0;
            // display_iter 的行号可能是负数（scrollback 区域），
            // 重新映射到 0~screen_lines：line + display_offset + 1 = 视口行号
            let visual_row = (abs_line + display_offset + 1) as f32;
            let px = offset_x + col_idx as f32 * cw;
            let py = visual_row * ch;

            let flags = cell.flags;
            let at_cursor =
                show_cursor && abs_line == cursor.point.line.0 && col_idx == cursor.point.column.0;
            if at_cursor && flags.contains(CellFlags::WIDE_CHAR) {
                cursor_cell_w = cw * 2.0;
            }

            // Hidden cells and wide-char spacers are not drawn; primary wide glyph
            // already covers both grid columns via cell_w = cw * 2.
            if flags.contains(CellFlags::HIDDEN) || flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }

            let mut fg = self.color_to_f32(content.colors, cell.fg, self.palette.foreground);
            let mut bg = self.color_to_f32(content.colors, cell.bg, self.palette.background);

            if flags.contains(CellFlags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(CellFlags::DIM) {
                fg[0] *= 0.5;
                fg[1] *= 0.5;
                fg[2] *= 0.5;
            }

            let selected = Self::is_selected(
                col_idx,
                abs_line,
                flags.contains(CellFlags::WIDE_CHAR),
                selection,
            );
            let search_kind = search_highlights
                .as_ref()
                .map(|h| search_highlight_kind(abs_line, col_idx, h))
                .unwrap_or(SearchHighlightKind::None);

            match resolve_cell_background_source(selected, search_kind) {
                CellBackgroundSource::Selection => {
                    std::mem::swap(&mut fg, &mut bg);
                    if bg == bg_default_f {
                        bg = self.palette.selection;
                    }
                }
                CellBackgroundSource::SearchCurrent => {
                    bg = Self::SEARCH_CURRENT_BG;
                    fg = Self::SEARCH_CURRENT_FG;
                }
                CellBackgroundSource::SearchMatch => {
                    bg = Self::SEARCH_MATCH_BG;
                }
                CellBackgroundSource::Cell => {}
            }

            let is_block_cursor_cell = is_block_cursor && at_cursor;
            if is_block_cursor_cell {
                bg = self.palette.cursor;
                fg = contrasting_cursor_fg(bg);
                block_cursor_drawn = true;
            }

            let mut gpu_flags: u32 = 0;
            if flags.intersects(CellFlags::ALL_UNDERLINES) {
                gpu_flags |= GPU_FLAG_UNDERLINE;
            }
            if flags.contains(CellFlags::STRIKEOUT) {
                gpu_flags |= GPU_FLAG_STRIKEOUT;
            }

            let bold = flags.contains(CellFlags::BOLD);
            let italic = flags.contains(CellFlags::ITALIC);

            let ch_char = cell.c;
            if ch_char == ' ' || ch_char == '\0' {
                if is_block_cursor_cell || bg != bg_default_f || gpu_flags != 0 {
                    let blank_w = if flags.contains(CellFlags::WIDE_CHAR) {
                        cw * 2.0
                    } else {
                        cw
                    };
                    instances.push(CellInstance {
                        pos: [px, py],
                        size: [blank_w, ch],
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        glyph_offset: [0.0, 0.0],
                        glyph_size: [0.0, 0.0],
                        fg,
                        bg,
                        flags: gpu_flags,
                        _pad: [0; 3],
                    });
                }
                continue;
            }

            // 默认按 emoji 呈现的字符，或带 U+FE0F 变体选择符的文本符号，
            // 优先使用系统彩色 emoji 字体。
            let color_emoji = crate::font_support::emoji_presentation(ch_char)
                || cell
                    .zerowidth()
                    .is_some_and(|zerowidth| zerowidth.contains(&'\u{FE0F}'));
            let glyph = self.atlas.ensure_glyph(
                &mut self.font_system,
                &mut self.swash_cache,
                ch_char,
                bold,
                italic,
                color_emoji,
            );
            // 彩色位图字形按图集里的 RGBA 原色输出，其余字形仍用终端前景色。
            if glyph.is_some_and(|glyph| glyph.is_color) {
                gpu_flags |= GPU_FLAG_COLOR_GLYPH;
            }

            let cell_w = if flags.contains(CellFlags::WIDE_CHAR) {
                cw * 2.0
            } else {
                cw
            };
            if let Some(g) = glyph {
                let glyph_w = g.width as f32;
                let glyph_h = g.height as f32;
                let offset_x = g.bearing_x as f32;
                let offset_y = g.bearing_y as f32;
                // 回退字体里的符号（⚠ ✔ ✗）和彩色 emoji 常比等宽单元格宽。
                // 只有横向溢出才走“背景 + 溢出字形”路径；负 bearing（斜体左侧
                // 外伸等）保持原来的基线定位，避免字形整体位移。
                let horizontal_overflow = offset_x + glyph_w > cell_w + 0.5;
                let vertical_overflow = offset_y < 0.0 || offset_y + glyph_h > ch + 0.5;
                if horizontal_overflow {
                    // 允许少量横向溢出：单色符号两侧各 2px，彩色 emoji 各 4px
                    //（emoji 后通常跟空格，稍宽不会压住正文）。
                    const MONO_OVERHANG_X: f32 = 2.0;
                    const COLOR_OVERHANG_X: f32 = 4.0;
                    let color_glyph = gpu_flags & GPU_FLAG_COLOR_GLYPH != 0;
                    let overhang = if color_glyph {
                        COLOR_OVERHANG_X
                    } else {
                        MONO_OVERHANG_X
                    };
                    let allowed_w = cell_w + overhang * 2.0;
                    let scale_x = (allowed_w / glyph_w).min(1.0);
                    let draw_w = (glyph_w * scale_x).max(1.0);
                    let box_x = (cell_w - draw_w) * 0.5;
                    let (draw_h, box_y) = if color_glyph {
                        // 彩色 emoji 保持宽高比并居中。
                        let scale = scale_x.min(ch / glyph_h);
                        let draw_h = (glyph_h * scale).max(1.0);
                        (draw_h, (ch - draw_h) * 0.5)
                    } else if vertical_overflow {
                        // 纵向也超出的单色字形：缩到行高内居中。
                        let scale_y = (ch / glyph_h).min(1.0);
                        let draw_h = (glyph_h * scale_y).max(1.0);
                        (draw_h, (ch - draw_h) * 0.5)
                    } else {
                        // 纵向未溢出时保留原始 bearing，避免基线平移。
                        (glyph_h, offset_y)
                    };
                    instances.push(CellInstance {
                        pos: [px, py],
                        size: [cell_w, ch],
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        glyph_offset: [0.0, 0.0],
                        glyph_size: [0.0, 0.0],
                        fg,
                        bg,
                        // 彩色标记只属于字形实例。
                        flags: gpu_flags & !GPU_FLAG_COLOR_GLYPH,
                        _pad: [0; 3],
                    });
                    overlay_glyphs.push(CellInstance {
                        pos: [px + box_x, py + box_y],
                        size: [draw_w, draw_h],
                        uv_pos: [g.x as f32, g.y as f32],
                        uv_size: [glyph_w, glyph_h],
                        glyph_offset: [0.0, 0.0],
                        glyph_size: [draw_w, draw_h],
                        fg,
                        bg: [0.0; 4],
                        // 下划线/删除线留在背景实例上；8 表示不绘制背景。
                        flags: (gpu_flags & GPU_FLAG_COLOR_GLYPH) | GPU_FLAG_NO_BACKGROUND,
                        _pad: [0; 3],
                    });
                } else {
                    instances.push(CellInstance {
                        pos: [px, py],
                        size: [cell_w, ch],
                        uv_pos: [g.x as f32, g.y as f32],
                        uv_size: [glyph_w, glyph_h],
                        glyph_offset: [offset_x, offset_y],
                        glyph_size: [glyph_w, glyph_h],
                        fg,
                        bg,
                        flags: gpu_flags,
                        _pad: [0; 3],
                    });
                }
            } else {
                instances.push(CellInstance {
                    pos: [px, py],
                    size: [cell_w, ch],
                    uv_pos: [0.0, 0.0],
                    uv_size: [0.0, 0.0],
                    glyph_offset: [0.0, 0.0],
                    glyph_size: [0.0, 0.0],
                    fg,
                    bg,
                    flags: gpu_flags,
                    _pad: [0; 3],
                });
            }
        }

        // 溢出的字形最后画，避免被后绘制的单元格背景/文字覆盖。
        instances.extend(overlay_glyphs);

        // Cursor：遵循终端实际 cursor.shape（Block / Beam / Underline / HollowBlock），
        // Block 光标已在单元格阶段反色绘制字形，这里仅补齐未命中的兜底块及其余形状。
        if show_cursor {
            let cx = offset_x + cursor.point.column.0 as f32 * cw;
            let cy = (cursor_viewport_line + 1) as f32 * ch;
            let mut push_cursor_rect = |pos: [f32; 2], size: [f32; 2]| {
                if size[0] <= 0.0 || size[1] <= 0.0 {
                    return;
                }
                instances.push(CellInstance {
                    pos,
                    size,
                    uv_pos: [0.0, 0.0],
                    uv_size: [0.0, 0.0],
                    glyph_offset: [0.0, 0.0],
                    glyph_size: [0.0, 0.0],
                    fg: self.palette.cursor,
                    bg: self.palette.cursor,
                    flags: 0,
                    _pad: [0; 3],
                });
            };
            match cursor.shape {
                CursorShape::Block => {
                    if !block_cursor_drawn {
                        push_cursor_rect([cx, cy], [cursor_cell_w, ch]);
                    }
                }
                CursorShape::Beam => {
                    push_cursor_rect([cx, cy], [2.0f32.min(cursor_cell_w), ch]);
                }
                CursorShape::Underline => {
                    let h = 2.0f32.min(ch);
                    push_cursor_rect([cx, cy + ch - h], [cursor_cell_w, h]);
                }
                CursorShape::HollowBlock => {
                    let t = 1.5f32.min(ch * 0.5).min(cursor_cell_w * 0.5);
                    push_cursor_rect([cx, cy], [cursor_cell_w, t]);
                    push_cursor_rect([cx, cy + ch - t], [cursor_cell_w, t]);
                    push_cursor_rect([cx, cy + t], [t, ch - 2.0 * t]);
                    push_cursor_rect([cx + cursor_cell_w - t, cy + t], [t, ch - 2.0 * t]);
                }
                CursorShape::Hidden => {}
            }
        }

        if instances.is_empty() && slot_index.is_none() {
            return;
        }

        let instance_bytes = bytemuck::cast_slice(&instances);
        let resources = if let Some(slot_index) = slot_index {
            while self.cached_pane_slots.len() <= slot_index {
                let uniform_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Cached Terminal Pane Uniforms"),
                    size: std::mem::size_of::<Uniforms>() as wgpu::BufferAddress,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Cached Terminal Pane Bind Group"),
                    layout: &self.bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&self.atlas_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                let instance_capacity = std::mem::size_of::<CellInstance>() as wgpu::BufferAddress;
                let instance_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Cached Terminal Cell Instances"),
                    size: instance_capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.cached_pane_slots.push(CachedPaneDrawSlot {
                    uniform_buffer,
                    bind_group,
                    instance_buffer,
                    instance_capacity,
                    instance_count: 0,
                    content_signature: None,
                    layout_key: None,
                });
            }

            let slot = &mut self.cached_pane_slots[slot_index];
            let required_capacity = instance_bytes.len() as wgpu::BufferAddress;
            if required_capacity > slot.instance_capacity {
                let instance_capacity = required_capacity.next_power_of_two();
                slot.instance_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Cached Terminal Cell Instances"),
                    size: instance_capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                slot.instance_capacity = instance_capacity;
            }
            gpu.queue
                .write_buffer(&slot.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
            if !instance_bytes.is_empty() {
                gpu.queue
                    .write_buffer(&slot.instance_buffer, 0, instance_bytes);
            }
            slot.instance_count = instances.len() as u32;
            slot.content_signature = Some(signature);
            slot.layout_key = Some(layout_key);
            PreparedPaneResources::Cached(slot_index)
        } else {
            let instance_buffer =
                gpu.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Transient Terminal Cell Instances"),
                        contents: instance_bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    });
            let uniform_buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Transient Terminal Pane Uniforms"),
                    contents: bytemuck::bytes_of(&uniforms),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Transient Terminal Pane Bind Group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.atlas_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            PreparedPaneResources::Transient {
                bind_group,
                instance_buffer,
                _uniform_buffer: uniform_buffer,
            }
        };

        self.prepared_pane_draws.push(PreparedPaneDraw {
            rect: pane,
            instance_count: instances.len() as u32,
            resources,
        });
    }

    /// Render every prepared terminal pane in one pass.
    pub fn render_prepared_panes(
        &mut self,
        gpu: &GpuState,
        view: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        if self.prepared_pane_draws.is_empty() {
            return;
        }

        if let Some((top, bottom)) = self.atlas.take_dirty_rows() {
            // 只上传新增字形所在行，避免每出现一个新字形就重传整张 16MiB 图集。
            let width = self.atlas.atlas_width;
            let row_bytes = (width * 4) as usize;
            let start = top as usize * row_bytes;
            let end = bottom as usize * row_bytes;
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: top, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &self.atlas.data[start..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(bottom - top),
                },
                wgpu::Extent3d {
                    width,
                    height: bottom - top,
                    depth_or_array_layers: 1,
                },
            );
        }

        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Terminal Panes Render Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rp.set_viewport(0.0, 0.0, gpu.width as f32, gpu.height as f32, 0.0, 1.0);
        rp.set_pipeline(&self.pipeline);

        for draw in &self.prepared_pane_draws {
            rp.set_scissor_rect(
                draw.rect.scissor_x,
                draw.rect.scissor_y,
                draw.rect.scissor_width,
                draw.rect.scissor_height,
            );
            match &draw.resources {
                PreparedPaneResources::Cached(slot_index) => {
                    let slot = &self.cached_pane_slots[*slot_index];
                    rp.set_bind_group(0, &slot.bind_group, &[]);
                    rp.set_vertex_buffer(0, slot.instance_buffer.slice(..));
                }
                PreparedPaneResources::Transient {
                    bind_group,
                    instance_buffer,
                    ..
                } => {
                    rp.set_bind_group(0, bind_group, &[]);
                    rp.set_vertex_buffer(0, instance_buffer.slice(..));
                }
            }
            rp.draw(0..6, 0..draw.instance_count);
        }
    }
}
