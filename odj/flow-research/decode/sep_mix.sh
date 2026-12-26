cd ~/w; mkdir -p chunks
for i in $(seq 0 7); do ffmpeg -v quiet -y -ss $((i*560)) -t 560 -i mix.wav chunks/c$i.wav; done
ls chunks/c*.wav | xargs -P 4 -I{} env OMP_NUM_THREADS=4 ~/v/bin/demucs -n htdemucs -j 1 -o sep {} > sep.log 2>&1
echo SEPDONE >> sep.log
