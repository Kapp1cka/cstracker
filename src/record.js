// Runs inside CS2 through HLAE. `job` is put before this by video.rs.
{
	const RUN_UP = 192; // ticks, for the picture and the camera to settle
	let take = 0;
	let step = 'seek';
	let last = -1;
	let since = 0;
	let quitAt = 0;

	const follow = (steamId) => {
		for (let i = 1; i <= 64; i++) {
			const e = mirv.getEntityFromIndex(i);
			if (e !== null && e.isPlayerController() && String(e.getSteamId()) === steamId) {
				mirv.exec('spec_mode 1');
				mirv.exec(`spec_player ${i}`);
				return;
			}
		}
	};
	const finish = () => {
		mirv.exec('mirv_streams record end');
		take++;
		step = 'seek';
		if (take === job.takes.length) quitAt = Date.now() + 2000;
	};

	mirv.events.clientFrameStageNotify.on('cstracker', () => {
		if (quitAt > 0) {
			if (Date.now() > quitAt) {
				quitAt = Infinity;
				mirv.exec('quit');
			}
			return;
		}
		if (!mirv.isPlayingDemo()) {
			// The demo ended before the clip did.
			if (step === 'record') {
				take = job.takes.length - 1;
				finish();
			}
			return;
		}
		// Several calls belong to one frame.
		const tick = mirv.getDemoTick();
		if (tick === undefined || tick < 1 || tick === last) return;
		last = tick;
		const { start, end, player, setup } = job.takes[take];
		const from = Math.max(1, start - RUN_UP);

		if (step === 'seek' || step === 'wait') {
			if (tick >= from - 64 && tick < start) {
				setup.forEach((c) => mirv.exec(c));
				follow(player);
				since = tick;
				step = 'run';
			} else if (step === 'seek') {
				job.setup.forEach((c) => mirv.exec(c));
				mirv.exec(`demo_gototick ${from}`);
				since = 0;
				step = 'wait';
			} else if (++since > 300) {
				// The game ignores a jump that comes too early.
				step = 'seek';
			}
		} else if (step === 'run') {
			if (tick >= start) {
				mirv.exec('mirv_streams record start');
				step = 'record';
			} else if (tick - since >= 32) {
				follow(player);
				since = tick;
			}
		} else if (tick >= end) {
			finish();
		}
	});
}
