#!/bin/zsh
# The tours' words in the narrator's voice (Kokoro bf_emma, a slow and relaxed 0.85: the user's choice for every
# video and tour), one Ogg Vorbis a line, 16 kHz mono: tours/voice/<tour>/<first 12 hex of sha256(the line)>.ogg, as the
# app looks for them (voice.rs). Run after changing a tour: only new lines are made, and lines no tour has any more
# are removed. Then commit tours/voice: the app downloads them on first use.
cd ${0:A:h}/..
M=~/.cache/hyperframes/tts
for f in tours/*.txt; do
  t=${f:t:r}; d=tours/voice/$t; mkdir -p $d; keep=()
  while IFS=$'\t' read -r act text; do
    [[ -z "$text" || "$act" == \#* || "$act" == name || "$act" == match ]] && continue
    h=$(printf %s "$text" | shasum -a 256 | cut -c1-12); keep+=($h.ogg)
    [[ -f $d/$h.ogg ]] && continue
    # how it's said: names the voice would misread
    say=${text//FM-1/F M 1}; say=${say//fm1-base/F M 1 base}; say=${say//isod89/isod eighty nine}
    say=${say//h1,/H one,}; say=${say//h1 /H one }; say=${say//h1./H one.}; say=${say//handy-1/handy one}
    ~/claude-apps/kokoro-env/bin/python $M/synth-v3.py $M/models/kokoro-v1.0.onnx $M/voices/voices-v1.0.bin "$say" bf_emma 0.85 /tmp/tv.wav >/dev/null 2>&1 || { echo "failed $t: $text"; exit 1; }
    # Ogg Vorbis (about 48 kbps: clear speech, a quarter of FLAC's size), written by libsndfile (this ffmpeg has no
    # libvorbis)
    ffmpeg -hide_banner -loglevel error -y -i /tmp/tv.wav -ac 1 -ar 16000 /tmp/tv16.wav
    ~/claude-apps/video-env/bin/python -c "import soundfile as s; y,r=s.read('/tmp/tv16.wav'); s.write('$d/$h.ogg', y, r, format='OGG', subtype='VORBIS', compression_level=0.6)"
    echo "$t $h (new)"
  done < $f
  for x in $d/*(N); do [[ ${keep[(Ie)${x:t}]} -eq 0 ]] && rm -f $x; done
done
du -sh tours/voice/*; for d in tours/voice/*; do echo "${d:t}: $(ls $d | wc -l) lines"; done
