use super::*;
use crate::audio::signals;

/// A second of something like a voice.
fn voice() -> Vec<i16> {
    (0..SAMPLE_RATE as usize).map(signals::voice).collect()
}

fn energy(samples: &[i16]) -> f64 {
    samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64
}

/// How alike two signals are, from 0 to 1, at the shift of `b` where they are most.
fn likeness(a: &[i16], b: &[i16]) -> f64 {
    let max_shift = FRAME_LEN;
    let a = &a[..a.len() - max_shift];
    (0..max_shift)
        .map(|shift| {
            let b = &b[shift..shift + a.len()];
            let dot: f64 = a
                .iter()
                .zip(b)
                .map(|(x, y)| f64::from(*x) * f64::from(*y))
                .sum();
            dot / (energy(a) * energy(b)).sqrt() / a.len() as f64
        })
        .fold(0.0, f64::max)
}

fn encode(encoder: &mut Encoder, samples: &[i16]) -> Vec<Vec<u8>> {
    let (frames, rest) = samples.as_chunks::<FRAME_LEN>();
    assert!(rest.is_empty());
    frames
        .iter()
        .map(|frame| encoder.encode(frame).unwrap())
        .collect()
}

#[test]
fn a_tone_survives() {
    // Not the voice above: the codec turns the phase of a voice's lowest harmonics, which
    // isn't heard but changes every sample.
    let tone: Vec<i16> = (0..SAMPLE_RATE as usize)
        .map(|n| signals::tone(n, 440.0))
        .collect();
    let packets = encode(&mut Encoder::new().unwrap(), &tone);
    let mut decoder = Decoder::new().unwrap();
    let heard: Vec<i16> = packets
        .iter()
        .flat_map(|packet| decoder.decode(packet).unwrap())
        .collect();
    assert_eq!(heard.len(), tone.len());
    let likeness = likeness(&tone, &heard);
    assert!(likeness > 0.95, "{likeness}");
}

#[test]
fn the_bitrate_is_kept() {
    for bitrate in [16_000, DEFAULT_BITRATE, 64_000] {
        let mut encoder = Encoder::new().unwrap();
        encoder.set_bitrate(bitrate);
        let bits: usize = encode(&mut encoder, &voice())
            .iter()
            .map(|p| p.len() * 8)
            .sum();
        let bits = bits as f64 / f64::from(bitrate);
        assert!((0.6..1.2).contains(&bits), "{bits} of {bitrate}");
    }
}

#[test]
fn a_lost_packet_is_rebuilt_from_the_next_one() {
    let voice = voice();
    let mut encoder = Encoder::new().unwrap();
    encoder.set_expected_loss(20);
    let packets = encode(&mut encoder, &voice);
    let lost = (20..).find(|n| carried(&packets[n + 1]) > 0).unwrap();

    let play = |fill: fn(&mut Decoder, &[u8]) -> Result<Vec<i16>>| {
        let mut decoder = Decoder::new().unwrap();
        for packet in &packets[..lost] {
            decoder.decode(packet).unwrap();
        }
        fill(&mut decoder, &packets[lost + 1]).unwrap()
    };
    let mut decoder = Decoder::new().unwrap();
    let original: Vec<Vec<i16>> = packets
        .iter()
        .map(|packet| decoder.decode(packet).unwrap())
        .collect();

    let error = |samples: &[i16]| {
        let difference: Vec<i16> = samples
            .iter()
            .zip(&original[lost])
            .map(|(a, b)| a.saturating_sub(*b))
            .collect();
        energy(&difference) / energy(&original[lost])
    };
    let rebuilt = error(&play(|decoder, next| decoder.recover(next)));
    let concealed = error(&play(|decoder, _| decoder.conceal()));
    assert!(rebuilt < 0.2, "{rebuilt}");
    assert!(rebuilt < concealed, "{rebuilt} against {concealed}");
}

#[test]
fn only_whole_frames_are_encoded() {
    let mut encoder = Encoder::new().unwrap();
    for len in [0, FRAME_LEN - 1, FRAME_LEN + 1] {
        assert_eq!(
            encoder.encode(&vec![0; len]),
            Err(Error::FrameLength { len })
        );
    }
}

#[test]
fn damaged_packets_do_no_harm() {
    let mut decoder = Decoder::new().unwrap();
    assert!(decoder.decode(&[]).is_err());
    for packet in encode(&mut Encoder::new().unwrap(), &voice())
        .iter()
        .take(4)
    {
        for i in 0..packet.len() {
            let mut damaged = packet.clone();
            damaged[i] ^= 0xff;
            for packet in [&damaged[..], &packet[..i]] {
                if let Ok(samples) = decoder.decode(packet) {
                    assert!(samples.len() <= MAX_PACKET_SAMPLES);
                }
                let _ = decoder.recover(packet);
            }
        }
    }
}

#[test]
fn what_a_packet_carries_is_known() {
    for (frames, protected) in [
        (1, true),
        (2, true),
        (3, true),
        (6, true),
        (1, false),
        (3, false),
    ] {
        let len = frames * FRAME_LEN;
        let mut encoder = Encoder::new().unwrap().inner;
        encoder.use_inband_fec = protected;
        encoder.packet_loss_perc = 20;
        let packets: Vec<Vec<u8>> = voice()[..len * 8]
            .chunks(len)
            .map(|samples| {
                let mut packet = vec![0; MAX_FRAME_BYTES * frames];
                let size = encoder.encode_s16(samples, len, &mut packet).unwrap();
                packet.truncate(size);
                packet
            })
            .collect();
        assert!(packets.iter().all(|packet| duration(packet) == Some(len)));
        let carried: Vec<usize> = packets[1..].iter().map(|packet| carried(packet)).collect();
        // Between syllables there may be none.
        let some = carried
            .iter()
            .filter(|n| (FRAME_LEN..=len).contains(n))
            .count();
        let none = carried.iter().filter(|n| **n == 0).count();
        assert_eq!(some + none, 7, "{frames}: {carried:?}");
        assert!(
            if protected { some >= 4 } else { some == 0 },
            "{frames}: {carried:?}"
        );
    }
    for nonsense in [&[][..], &[0xff, 0xff], &[3], &[0x4b, 0x80]] {
        assert_eq!(
            (duration(nonsense), carried(nonsense)),
            (None, 0),
            "{nonsense:?}"
        );
    }
}
