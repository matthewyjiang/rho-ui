use super::*;

const CAT: Look = Look {
    shape: Shape::Cat,
    material: Material::Flat,
    body: [248, 160, 28],
    eyes: [28, 29, 33],
    depth: 6,
};

#[test]
fn saved_ids_select_the_same_drawing() {
    for shape in Shape::ALL {
        assert_eq!(Shape::from_id(shape.id()), Some(*shape));
    }
    for finish in Material::ALL {
        assert_eq!(Material::from_id(finish.id()), Some(*finish));
    }
    assert_eq!(Material::from_id("unknown"), None);
    assert_eq!(Shape::from_id("unknown"), None);
}

#[test]
fn portraits_fit_and_have_two_eyes() {
    for &shape in Shape::ALL {
        for depth in [3, 8] {
            let frame = still(
                &Look {
                    shape,
                    depth,
                    eyes: [255, 0, 255],
                    ..CAT
                },
                96,
            );
            let mut eyes = [[false; 96]; 96];
            for (i, p) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % 96, i / 96);
                if x == 0 || x == 95 || y == 0 || y == 95 {
                    assert_eq!(p[3], 0, "{shape:?} at {depth}");
                }
                eyes[y][x] = *p == [255, 0, 255, 255];
            }
            assert_eq!(
                eyes.iter()
                    .map(|row| row.array_windows().filter(|&&v| v == [false, true]).count())
                    .max(),
                Some(2),
                "{shape:?} at {depth}"
            );
        }
    }
}

#[test]
fn matte_mesh_is_closed_above_the_eyes() {
    let frame = still(
        &Look {
            material: Material::Matte,
            ..CAT
        },
        320,
    );
    for row in frame
        .rgba
        .as_chunks::<{ 320 * 4 }>()
        .0
        .iter()
        .skip(80)
        .take(80)
    {
        assert!(row[90 * 4..200 * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 255));
    }
}

#[test]
fn black_bodies_have_a_visible_edge_on_black() {
    for side in [28, 96, 144] {
        for &material in Material::ALL {
            let frame = still(
                &Look {
                    material,
                    body: [0; 3],
                    eyes: [0; 3],
                    ..CAT
                },
                side,
            );
            let width = usize::try_from(side).expect("pixel width");
            let visible = frame
                .rgba
                .chunks_exact(width * 4)
                .filter_map(|row| row.as_chunks::<4>().0.iter().find(|p| p[3] >= 64))
                .filter(|p| {
                    p[..3]
                        .iter()
                        .all(|&c| u16::from(c) * u16::from(p[3]) >= 17 * 255)
                })
                .count();
            assert!(
                visible >= width / 3,
                "{material:?} at {side}: {visible} rows"
            );
        }
    }
}

#[test]
fn upstream_at_rest_and_at_work() {
    let scene =
        tiny_skia::Pixmap::decode_png(include_bytes!("reference/cat.png")).expect("upstream sheet");
    assert_eq!(scene.width(), 56);
    assert_eq!(
        usize::try_from(scene.height()).expect("sheet height"),
        112 * Material::ALL.len()
    );
    let rows = scene.data().as_chunks::<{ 56 * 56 * 4 * 2 }>().0.iter();
    for (&material, row) in Material::ALL.iter().zip(rows) {
        let look = Look { material, ..CAT };
        let poses = [cpu::Quality::Still, cpu::Quality::Moving].map(|quality| {
            let mut painter = Painter::new(
                look.shape,
                material,
                look.depth,
                56,
                quality,
                Tint::Upstream,
            );
            painter.colours(look.body, look.eyes);
            if quality == cpu::Quality::Moving {
                painter.draw(Some(Duration::ZERO));
                painter.draw(Some(Duration::from_millis(750)))
            } else {
                painter.draw(None)
            }
        });
        for (frame, reference) in poses
            .iter()
            .zip(row.as_chunks::<{ 56 * 56 * 4 }>().0.iter())
        {
            let width = usize::try_from(frame.width).expect("picture width");
            let margin = (width - 56) / 2;
            let actual = frame
                .rgba
                .chunks_exact(width * 4)
                .flat_map(|r| r[margin * 4..(margin + 56) * 4].as_chunks::<4>().0.iter())
                .flat_map(|p| {
                    let c = tiny_skia::ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                });
            let difference: u32 = actual
                .zip(reference)
                .map(|(a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            let mean = f64::from(difference) / (56. * 56. * 4.);
            let limit = match material {
                Material::Flat | Material::Soft | Material::Matte => 0.5,
                Material::Fluffy if margin == 0 => 0.5,
                _ => 2.5,
            };
            assert!(mean < limit, "{material:?}, margin {margin}: {mean}");
        }
    }
}

#[test]
fn a_late_first_tick_shows_the_same_working_ribbon() {
    fn off_thread<T: Send + 'static>() {}
    off_thread::<Moving>();
    off_thread::<Frame>();
    off_thread::<Look>();
    let mut regular = Moving::new(CAT, 56);
    for tick in 0..56 {
        regular.frame(Duration::from_millis(40 * tick));
    }
    let elapsed = Duration::from_millis(2240);
    let late = Moving::new(CAT, 56).frame(elapsed);
    assert_eq!(late.rgba, regular.frame(elapsed).rgba);
}

#[test]
fn changing_icon_size_keeps_the_body_colour() {
    // A patch on the cat's belly, clear of eyes, rim and tail.
    for material in [Material::Soft, Material::Glass] {
        let means = [40, 56, 96].map(|side| {
            let frame = still(&Look { material, ..CAT }, side);
            let n = usize::try_from(side).expect("icon width");
            let mut sum = [0_u32; 3];
            let mut count = 0;
            for y in n * 63 / 100..n * 79 / 100 {
                for x in n * 34 / 100..n * 59 / 100 {
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += u32::from(frame.rgba[4 * (y * n + x) + c]);
                    }
                    count += 1;
                }
            }
            sum.map(|total| total / count)
        });
        for mean in means {
            for (c, reference) in mean.into_iter().zip(means[2]) {
                assert!(c.abs_diff(reference) <= 3, "{material:?}: {means:?}");
            }
        }
    }
}

#[test]
fn orange_glass_keeps_dark_neutral_eyes() {
    let frame = still(
        &Look {
            material: Material::Glass,
            ..CAT
        },
        56,
    );
    for x in [19, 27] {
        let start = (21 * 56 + x) * 4;
        let eye = &frame.rgba[start..start + 3];
        assert!(eye[0].abs_diff(eye[2]) < 8 && eye[0] < 55, "{eye:?}");
    }
}

#[test]
fn changing_colours_updates_the_whole_portrait() {
    fn off_thread<T: Send + 'static>() {}
    off_thread::<Prepared>();
    for &material in Material::ALL {
        let mut p = Prepared::new(Shape::Bear, material, 6, 56);
        p.still([0; 3], [255; 3]);
        for eyes in [[255; 3], [28, 29, 33]] {
            let look = Look {
                shape: Shape::Bear,
                material,
                eyes,
                ..CAT
            };
            assert!(
                p.still(look.body, eyes).rgba == still(&look, 56).rgba,
                "{material:?}"
            );
        }
    }
}
