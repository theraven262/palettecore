use super::Palette;

impl Palette {
    /*
    pub fn draw(&self, target_path: PathBuf) {
        let canvas = SVGBackend::new(&target_path, (1920, 1080)).into_drawing_area();
        canvas
            .fill(&RGBColor {
                0: 64,
                1: 64,
                2: 64,
            })
            .unwrap();
        let mut chart = ChartBuilder::on(&canvas)
            .caption("Colors in this palette", ("sans-serif", 50).into_font())
            .margin(20)
            .x_label_area_size(30)
            .y_label_area_size(30)
            .build_cartesian_2d(0f32..40f32, 0f32..1f32)
            .unwrap();
        chart.configure_mesh().draw().unwrap();

        for range in &self.ranges {
            let mut colors = self.spill_core_colors(&range);
            let range_color = Oklch::from_color(
                colors
                    .iter()
                    .max_by(|a, b| {
                        let a_lch: Oklcha = a.inner.into_color();
                        let b_lch: Oklcha = b.inner.into_color();

                        a_lch.chroma.partial_cmp(&b_lch.chroma).unwrap()
                    })
                    .unwrap()
                    .inner,
            );

            let range_color = <[f32; 3]>::from(Srgb::from_color(range_color).into_components());
            let range_color: Vec<u8> = range_color.iter().map(|x| (x * 255f32) as u8).collect();
            let range_color = RGBColor {
                0: range_color[0],
                1: range_color[1],
                2: range_color[2],
            };

            colors.sort_by(|a, b| a.inner.l.partial_cmp(&b.inner.l).unwrap());
            let xy_values: Vec<(f32, f32)> = colors
                .iter()
                .enumerate()
                .map(|(x, y)| (x as f32, y.inner.l))
                .collect();

            chart
                .draw_series(LineSeries::new(xy_values, range_color.filled()).point_size(4))
                .unwrap()
                .label(range.name.clone())
                .legend(move |(x, y)| PathElement::new(vec![(x, y), (x + 20, y)], range_color));
        }
        chart
            .configure_series_labels()
            .background_style(&WHITE.mix(0.8))
            .border_style(&BLACK)
            .draw()
            .unwrap();
        canvas.present().unwrap();
    }
    pub fn draw_comparison(&self, other: &Palette, target_path: PathBuf) {
        let canvas = SVGBackend::new(&target_path, (1920, 1080)).into_drawing_area();
        canvas
            .fill(&RGBColor {
                0: 64,
                1: 64,
                2: 64,
            })
            .unwrap();
        let mut chart = ChartBuilder::on(&canvas)
            .caption("Colors in this palette", ("sans-serif", 50).into_font())
            .margin(20)
            .x_label_area_size(30)
            .y_label_area_size(30)
            .build_cartesian_2d(0f32..40f32, 0f32..1f32)
            .unwrap();
        chart.configure_mesh().draw().unwrap();

        for range in &self.ranges {
            let mut colors = self.spill_core_colors(&range);
            let range_color = Oklch::from_color(
                colors
                    .iter()
                    .max_by(|a, b| {
                        let a_lch: Oklcha = a.inner.into_color();
                        let b_lch: Oklcha = b.inner.into_color();

                        a_lch.chroma.partial_cmp(&b_lch.chroma).unwrap()
                    })
                    .unwrap()
                    .inner,
            );

            let range_color = <[f32; 3]>::from(Srgb::from_color(range_color).into_components());
            let range_color: Vec<u8> = range_color.iter().map(|x| (x * 255f32) as u8).collect();
            let range_color = RGBColor {
                0: range_color[0],
                1: range_color[1],
                2: range_color[2],
            };

            colors.sort_by(|a, b| a.inner.l.partial_cmp(&b.inner.l).unwrap());
            let xy_values: Vec<(f32, f32)> = colors
                .iter()
                .enumerate()
                .map(|(x, y)| (x as f32, y.inner.l))
                .collect();

            chart
                .draw_series(LineSeries::new(xy_values, range_color.filled()).point_size(4))
                .unwrap()
                .label(range.name.clone())
                .legend(move |(x, y)| PathElement::new(vec![(x, y), (x + 20, y)], range_color));
        }
        for range in &other.ranges {
            let mut colors = other.spill_core_colors(&range);
            let range_color = Oklch::from_color(
                colors
                    .iter()
                    .max_by(|a, b| {
                        let a_lch: Oklcha = a.inner.into_color();
                        let b_lch: Oklcha = b.inner.into_color();

                        a_lch.chroma.partial_cmp(&b_lch.chroma).unwrap()
                    })
                    .unwrap()
                    .inner,
            );

            let range_color = <[f32; 3]>::from(Srgb::from_color(range_color).into_components());
            let range_color: Vec<u8> = range_color.iter().map(|x| (x * 255f32) as u8).collect();
            let range_color = RGBColor {
                0: range_color[0],
                1: range_color[1],
                2: range_color[2],
            };

            colors.sort_by(|a, b| a.inner.l.partial_cmp(&b.inner.l).unwrap());
            let xy_values: Vec<(f32, f32)> = colors
                .iter()
                .enumerate()
                .map(|(x, y)| (x as f32, y.inner.l))
                .collect();

            chart
                .draw_series(DashedLineSeries::new(xy_values, 4, 4, range_color.filled()))
                .unwrap()
                .label(range.name.clone())
                .legend(move |(x, y)| {
                    PathElement::new(vec![(x, y - 10), (x + 20, y + 10)], range_color)
                });
        }
        chart
            .configure_series_labels()
            .background_style(&WHITE.mix(0.8))
            .border_style(&BLACK)
            .draw()
            .unwrap();
        canvas.present().unwrap();
    }*/
}
