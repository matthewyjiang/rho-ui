//! From a stream's stored values to the red, green and blue it means.

/// How a clip stores its colors: a BT.601 or BT.709 matrix, and values that
/// span the whole byte or the narrower range of television.
///
/// The factors follow from the matrix's weights for red and blue (H.264, table
/// E-5) and from the range: 219 steps of luma and 224 of chroma, or 255 of
/// both. They have ten fractional bits, or eight for the sum of four `luma`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Colors {
    black: i32,
    luma: i32,
    red_v: i32,
    green_u: i32,
    green_v: i32,
    blue_u: i32,
}

/// What the darkest and the brightest value stand for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Range {
    /// Black is 16 and white 235, as in television.
    Limited,
    /// The whole byte.
    Full,
}

const BT601: Colors = Colors {
    black: 16,
    luma: 298,
    red_v: 1_634,
    green_u: -401,
    green_v: -832,
    blue_u: 2_066,
};
const BT601_FULL: Colors = Colors {
    black: 0,
    luma: 256,
    red_v: 1_436,
    green_u: -352,
    green_v: -731,
    blue_u: 1_815,
};
const BT709: Colors = Colors {
    black: 16,
    luma: 298,
    red_v: 1_836,
    green_u: -218,
    green_v: -546,
    blue_u: 2_163,
};
const BT709_FULL: Colors = Colors {
    black: 0,
    luma: 256,
    red_v: 1_613,
    green_u: -192,
    green_v: -479,
    blue_u: 1_900,
};

impl Colors {
    /// For a stream's `matrix_coefficients`, if it gives any, and its range,
    /// in pictures stored `height` rows high.
    ///
    /// Without a matrix, as Chromium guesses: BT.709 from 720 rows up
    /// (`AVStreamToVideoDecoderConfig` in `media/ffmpeg/ffmpeg_common.cc`), but
    /// BT.601 for a full range (`media/filters/ffmpeg_video_decoder.cc`). It
    /// takes RGB, which 4:2:0 can't be, for BT.709 too.
    pub(super) fn of(matrix: Option<u32>, range: Range, height: u32) -> Self {
        let bt709 = match matrix {
            Some(0 | 1) => true,
            None | Some(2) => range == Range::Limited && height >= 720,
            Some(_) => false,
        };
        match (range, bt709) {
            (Range::Limited, false) => BT601,
            (Range::Limited, true) => BT709,
            (Range::Full, false) => BT601_FULL,
            (Range::Full, true) => BT709_FULL,
        }
    }

    /// Whether the values span the whole byte.
    pub(super) fn full(self) -> bool {
        self.black == 0
    }

    /// Red, green and blue for the average of four `luma` values and their
    /// pair of chroma values.
    ///
    /// # Panics
    /// Never: each is clamped to a byte.
    #[inline]
    pub fn rgb(self, luma: [u8; 4], [u, v]: [u8; 2]) -> [u8; 3] {
        let sum: i32 = luma.into_iter().map(i32::from).sum();
        let light = self.luma * (sum - 4 * self.black) + 512;
        let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
        let channel =
            |tint: i32| u8::try_from(((light + tint) >> 10).clamp(0, 255)).expect("clamped byte");
        [
            channel(self.red_v * v),
            channel(self.green_u * u + self.green_v * v),
            channel(self.blue_u * u),
        ]
    }
}
