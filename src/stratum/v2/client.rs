use std::sync::Arc;

use binary_sv2::{
    decodable::{DecodableField, FieldMarker},
    Deserialize, GetSize, Serialize as Bv2Serialize,
};
use buffer_sv2::{Buffer as IsBuffer, BufferFromSystemMemory};
use codec_sv2::{
    self, Error as CodecError, HandshakeRole, NoiseEncoder, StandardNoiseDecoder, State,
};
use common_messages_sv2::{Protocol, SetupConnection, SetupConnectionSuccess};
use framing_sv2::framing::{Frame, Sv2Frame};
use mining_sv2::{
    MESSAGE_TYPE_NEW_MINING_JOB, MESSAGE_TYPE_OPEN_STANDARD_MINING_CHANNEL,
    MESSAGE_TYPE_OPEN_STANDARD_MINING_CHANNEL_SUCCESS, MESSAGE_TYPE_SET_CUSTOM_MINING_JOB,
    MESSAGE_TYPE_SET_CUSTOM_MINING_JOB_ERROR, MESSAGE_TYPE_SET_CUSTOM_MINING_JOB_SUCCESS,
    MESSAGE_TYPE_SET_GROUP_CHANNEL, MESSAGE_TYPE_SET_TARGET,
    MESSAGE_TYPE_MINING_SET_NEW_PREV_HASH, MESSAGE_TYPE_SUBMIT_SHARES_STANDARD,
    MESSAGE_TYPE_SUBMIT_SHARES_SUCCESS, OpenStandardMiningChannel,
    OpenStandardMiningChannelSuccess, NewMiningJob, SetCustomMiningJob,
    SetCustomMiningJobError, SetCustomMiningJobSuccess, SetGroupChannel, SetNewPrevHash,
    SetTarget, SubmitSharesStandard,
};
use noise_sv2::INITIATOR_EXPECTED_HANDSHAKE_MESSAGE_SIZE;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing;

use super::super::super::config::PoolConfig;
use super::super::super::fee::DevFeeScheduler;
use super::super::super::telemetry::Stats;
use super::super::super::algo::AlgoRuntime;
use super::super::super::worker::{Job, Share};

/// Raw SV2-encoded message payload implementing binary_sv2 traits
/// for use as the frame payload type in NoiseEncoder / StandardNoiseDecoder.
#[derive(Clone, Debug)]
pub struct RawMessage(Vec<u8>);

impl Bv2Serialize for RawMessage {
    fn to_bytes(self, dst: &mut [u8]) -> Result<usize, binary_sv2::Error> {
        let len = self.0.len();
        if dst.len() < len {
            return Err(binary_sv2::Error::WriteError(len, dst.len()));
        }
        dst[..len].copy_from_slice(&self.0);
        Ok(len)
    }
}

impl GetSize for RawMessage {
    fn get_size(&self) -> usize {
        self.0.len()
    }
}

impl<'a> Deserialize<'a> for RawMessage {
    fn get_structure(
        _data: &[u8],
    ) -> Result<Vec<FieldMarker>, binary_sv2::Error> {
        Ok(Vec::new())
    }

    fn from_decoded_fields(
        _data: Vec<DecodableField<'a>>,
    ) -> Result<Self, binary_sv2::Error> {
        Ok(RawMessage(Vec::new()))
    }

    fn from_bytes(data: &'a mut [u8]) -> Result<Self, binary_sv2::Error> {
        Ok(RawMessage(data.to_vec()))
    }
}

const EXT_TYPE_NO_EXTENSION: u16 = 0;
const EXT_TYPE_MINING: u16 = 1;

const MSG_TYPE_SETUP_CONNECTION: u8 = 0;
const MSG_TYPE_SETUP_CONNECTION_SUCCESS: u8 = 1;

type Slice = <BufferFromSystemMemory as IsBuffer>::Slice;
type CodecFrame = Sv2Frame<RawMessage, Slice>;

pub struct StratumV2Client {
    pool: PoolConfig,
    job_tx: tokio::sync::broadcast::Sender<Job>,
    share_rx: tokio::sync::mpsc::UnboundedReceiver<Share>,
    dev_fee: DevFeeScheduler,
    stats: Arc<Stats>,
    #[allow(dead_code)]
    algo: Arc<AlgoRuntime>,
    channel_id: u32,
    request_id: u32,
    current_target: [u8; 32],
    prev_hash: [u8; 32],
}

impl StratumV2Client {
    pub fn new(
        pool: PoolConfig,
        job_tx: tokio::sync::broadcast::Sender<Job>,
        share_rx: tokio::sync::mpsc::UnboundedReceiver<Share>,
        stats: Arc<Stats>,
        algo: Arc<AlgoRuntime>,
    ) -> Self {
        Self {
            pool,
            job_tx,
            share_rx,
            dev_fee: DevFeeScheduler::new(),
            stats,
            algo,
            channel_id: 0,
            request_id: 1,
            current_target: [0xFFu8; 32],
            prev_hash: [0u8; 32],
        }
    }

    pub async fn run(&mut self) -> Result<(), super::super::super::error::Error> {
        loop {
            match self.connect_and_mine().await {
                Ok(_) => tracing::info!("SV2 connection ended, reconnecting..."),
                Err(e) => tracing::error!("SV2 error: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }

    async fn connect_and_mine(&mut self) -> Result<(), super::super::super::error::Error> {
        let connect_url = if self.dev_fee.is_dev_job() {
            self.dev_fee.dev_pool_url()
        } else {
            &self.pool.url
        };

        tracing::info!("connecting to SV2 pool: {connect_url}");
        let mut stream = TcpStream::connect(connect_url)
            .await
            .map_err(|e| {
                super::super::super::error::Error::Stratum(format!(
                    "SV2 connect: {e}"
                ))
            })?;
        tracing::info!("connected to SV2 pool");

        let mut state = self.handshake(&mut stream).await?;
        let mut encoder = NoiseEncoder::<RawMessage>::new();
        let mut decoder = StandardNoiseDecoder::<RawMessage>::new();

        self.setup_connection(&mut stream, &mut encoder, &mut decoder, &mut state)
            .await?;
        self.open_channel(&mut stream, &mut encoder, &mut decoder, &mut state)
            .await?;
        self.message_loop(&mut stream, &mut encoder, &mut decoder, &mut state)
            .await
    }

    /// Noise NX handshake as initiator.
    async fn handshake(
        &mut self,
        stream: &mut TcpStream,
    ) -> Result<State, super::super::super::error::Error> {
        let initiator = noise_sv2::Initiator::without_pk().map_err(|e| {
            super::super::super::error::Error::Stratum(format!(
                "initiator: {:?}", e
            ))
        })?;
        let role = HandshakeRole::Initiator(initiator);
        let mut state = State::initialized(role);

        let msg0 = state.step_0().map_err(|e| {
            super::super::super::error::Error::Stratum(format!("step_0: {:?}", e))
        })?;
        stream
            .write_all(&msg0.get_payload_when_handshaking())
            .await
            .map_err(|e| super::super::super::error::Error::Stratum(format!("write: {e}")))?;
        tracing::debug!("handshake step_0 sent");

        let mut response = [0u8; INITIATOR_EXPECTED_HANDSHAKE_MESSAGE_SIZE];
        stream.read_exact(&mut response).await.map_err(|e| {
            super::super::super::error::Error::Stratum(format!("handshake read: {e}"))
        })?;
        tracing::debug!("handshake response received");

        let transport = state.step_2(response).map_err(|e| {
            super::super::super::error::Error::Stratum(format!("step_2: {:?}", e))
        })?;

        match transport {
            State::Transport(c) => {
                tracing::info!("noise handshake complete");
                Ok(State::with_transport_mode(c))
            }
            _ => Err(super::super::super::error::Error::Stratum(
                "handshake did not reach transport".into(),
            )),
        }
    }

    /// Send SetupConnection and verify SetupConnectionSuccess.
    async fn setup_connection(
        &mut self,
        stream: &mut TcpStream,
        encoder: &mut NoiseEncoder<RawMessage>,
        decoder: &mut StandardNoiseDecoder<RawMessage>,
        state: &mut State,
    ) -> Result<(), super::super::super::error::Error> {
        let msg = SetupConnection {
            protocol: Protocol::MiningProtocol,
            min_version: 2,
            max_version: 2,
            flags: 0,
            endpoint_host: "".to_string().try_into().unwrap(),
            endpoint_port: 0,
            vendor: "DodaRig".to_string().try_into().unwrap(),
            hardware_version: "0.1.0".to_string().try_into().unwrap(),
            firmware: "0.1.0".to_string().try_into().unwrap(),
            device_id: "".to_string().try_into().unwrap(),
        };

        let mut buf = vec![0u8; msg.get_size()];
        msg.to_bytes(&mut buf)
            .map_err(|e| super::super::super::error::Error::Stratum(format!("setup_conn serialize: {:?}", e)))?;

        self.send_raw(stream, encoder, state, RawMessage(buf), MSG_TYPE_SETUP_CONNECTION, EXT_TYPE_NO_EXTENSION, false).await?;
        tracing::debug!("SetupConnection sent");

        let mut frame = self.read_frame(stream, decoder, state).await?;
        let hdr = frame.get_header().ok_or_else(|| {
            super::super::super::error::Error::Stratum("no header".into())
        })?;
        if hdr.msg_type() != MSG_TYPE_SETUP_CONNECTION_SUCCESS {
            return Err(super::super::super::error::Error::Stratum(
                format!("expected SetupConnectionSuccess, got {}", hdr.msg_type()),
            ));
        }
        let payload_bytes = frame.payload();
        let payload_slice: &[u8] = payload_bytes.as_ref();
        let mut payload = payload_slice.to_vec();
        let _success = SetupConnectionSuccess::from_bytes(&mut payload)
            .map_err(|e| super::super::super::error::Error::Stratum(
                format!("decode SetupConnectionSuccess: {:?}", e)
            ))?;
        tracing::info!("SetupConnection accepted");
        Ok(())
    }

    /// Open a standard mining channel.
    async fn open_channel(
        &mut self,
        stream: &mut TcpStream,
        encoder: &mut NoiseEncoder<RawMessage>,
        decoder: &mut StandardNoiseDecoder<RawMessage>,
        state: &mut State,
    ) -> Result<(), super::super::super::error::Error> {
        let req_id = self.next_request_id();
        let user_bytes = self.pool.user.as_bytes().to_vec();

        let msg = OpenStandardMiningChannel {
            request_id: req_id.into(),
            user_identity: user_bytes.try_into().map_err(|_| {
                super::super::super::error::Error::Stratum("bad user_identity".into())
            })?,
            nominal_hash_rate: 0.0,
            max_target: [0xFFu8; 32].into(),
        };

        let mut buf = vec![0u8; msg.get_size()];
        msg.to_bytes(&mut buf)
            .map_err(|e| super::super::super::error::Error::Stratum(
                format!("serialize OpenStandardMiningChannel: {:?}", e)
            ))?;

        self.send_raw(stream, encoder, state, RawMessage(buf), MESSAGE_TYPE_OPEN_STANDARD_MINING_CHANNEL, EXT_TYPE_MINING, false).await?;
        tracing::debug!("OpenStandardMiningChannel sent");

        let mut frame = self.read_frame(stream, decoder, state).await?;
        let hdr = frame.get_header().ok_or_else(|| {
            super::super::super::error::Error::Stratum("no header".into())
        })?;
        if hdr.msg_type() != MESSAGE_TYPE_OPEN_STANDARD_MINING_CHANNEL_SUCCESS {
            return Err(super::super::super::error::Error::Stratum(
                format!("expected OpenStandardMiningChannelSuccess, got {}", hdr.msg_type()),
            ));
        }
        let payload_bytes = frame.payload();
        let payload_slice: &[u8] = payload_bytes.as_ref();
        let mut payload = payload_slice.to_vec();
        let success = OpenStandardMiningChannelSuccess::from_bytes(&mut payload)
            .map_err(|e| super::super::super::error::Error::Stratum(
                format!("decode OpenStandardMiningChannelSuccess: {:?}", e)
            ))?;

        self.channel_id = success.channel_id;
        tracing::info!("channel opened: id={}", self.channel_id);
        Ok(())
    }

    /// Main loop: read and dispatch SV2 frames, submit shares.
    async fn message_loop(
        &mut self,
        stream: &mut TcpStream,
        encoder: &mut NoiseEncoder<RawMessage>,
        decoder: &mut StandardNoiseDecoder<RawMessage>,
        state: &mut State,
    ) -> Result<(), super::super::super::error::Error> {
        loop {
            // Drain pending shares (non-blocking)
            while let Ok(share) = self.share_rx.try_recv() {
                self.send_share(&share, encoder, state, stream).await?;
            }

            // Try to decode buffered frames
            match decoder.next_frame(state) {
                Ok(Frame::Sv2(frame)) => {
                    self.handle_frame(frame).await?;
                    continue;
                }
                Ok(Frame::HandShake(_)) => {
                    tracing::warn!("unexpected handshake frame in transport");
                }
                Err(CodecError::MissingBytes(_)) => {}
                Err(e) => {
                    return Err(super::super::super::error::Error::Stratum(
                        format!("decode: {e}"),
                    ));
                }
            }

            // Read next chunk from TCP
            let buf = decoder.writable();
            if buf.is_empty() {
                // Decoder is saturated – shouldn't happen
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                continue;
            }
            let n = stream.read(buf).await.map_err(|e| {
                super::super::super::error::Error::Stratum(format!("read: {e}"))
            })?;
            if n == 0 {
                return Err(super::super::super::error::Error::Stratum(
                    "connection closed".into(),
                ));
            }
        }
    }

    /// Encode a raw payload and write it over the encrypted stream.
    async fn send_raw(
        &mut self,
        stream: &mut TcpStream,
        encoder: &mut NoiseEncoder<RawMessage>,
        state: &mut State,
        payload: RawMessage,
        msg_type: u8,
        ext_type: u16,
        channel_msg: bool,
    ) -> Result<(), super::super::super::error::Error> {
        let sv2 = Sv2Frame::<RawMessage, Slice>::from_message(payload, msg_type, ext_type, channel_msg)
            .ok_or_else(|| super::super::super::error::Error::Stratum("Sv2Frame::from_message".into()))?;
        let item = Frame::Sv2(sv2);
        let enc = encoder.encode(item, state)
            .map_err(|e| super::super::super::error::Error::Stratum(format!("encode: {e}")))?;
        stream.write_all(enc.as_ref()).await
            .map_err(|e| super::super::super::error::Error::Stratum(format!("write: {e}")))?;
        Ok(())
    }

    /// Read one complete SV2 frame from the stream (blocks until fully received).
    async fn read_frame(
        &mut self,
        stream: &mut TcpStream,
        decoder: &mut StandardNoiseDecoder<RawMessage>,
        state: &mut State,
    ) -> Result<CodecFrame, super::super::super::error::Error> {
        loop {
            match decoder.next_frame(state) {
                Ok(Frame::Sv2(frame)) => return Ok(frame),
                Ok(_) => {
                    return Err(super::super::super::error::Error::Stratum(
                        "unexpected handshake frame".into(),
                    ));
                }
                Err(CodecError::MissingBytes(_)) => {
                    let buf = decoder.writable();
                    if buf.is_empty() {
                        return Err(super::super::super::error::Error::Stratum(
                            "writable empty".into(),
                        ));
                    }
                    let n = stream.read(buf).await.map_err(|e| {
                        super::super::super::error::Error::Stratum(format!("read: {e}"))
                    })?;
                    if n == 0 {
                        return Err(super::super::super::error::Error::Stratum(
                            "connection closed".into(),
                        ));
                    }
                }
                Err(e) => {
                    return Err(super::super::super::error::Error::Stratum(
                        format!("decode: {e}"),
                    ));
                }
            }
        }
    }

    /// Handle an incoming SV2 frame.
    async fn handle_frame(
        &mut self,
        mut frame: CodecFrame,
    ) -> Result<(), super::super::super::error::Error> {
        let hdr = frame.get_header().ok_or_else(|| {
            super::super::super::error::Error::Stratum("no header".into())
        })?;
        let msg_type = hdr.msg_type();
        let ext_type = hdr.ext_type() & 0x7FFF;
        let payload_bytes = frame.payload();
        let payload: &[u8] = payload_bytes.as_ref();

        match (ext_type, msg_type) {
            (0, MSG_TYPE_SETUP_CONNECTION_SUCCESS) => {
                tracing::debug!("SetupConnection success (re-confirm)");
            }
            (1, MESSAGE_TYPE_NEW_MINING_JOB) => {
                let mut pm = payload.to_vec();
                let job = NewMiningJob::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("NewMiningJob: {:?}", e)
                    ))?;
                let is_dev = self.dev_fee.is_dev_job();
                let mut blob = vec![0u8; 76];
                blob[0..4].copy_from_slice(&job.version.to_le_bytes());
                blob[4..36].copy_from_slice(&self.prev_hash);
                let mut ntime_bytes = [0u8; 4];
                if job.min_ntime.to_bytes(&mut ntime_bytes).is_ok() {
                    blob[68..72].copy_from_slice(&ntime_bytes);
                }

                let internal = Job {
                    id: job.job_id.to_string(),
                    blob,
                    target: self.current_target,
                    seed_hash: self.prev_hash,
                    clean_jobs: true,
                    is_devfee: is_dev,
                    height: 0,
                };
                tracing::info!(
                    "new SV2 job: id={} channel={}{}",
                    job.job_id, job.channel_id,
                    if is_dev { " [DEV]" } else { "" }
                );
                let _ = self.job_tx.send(internal);
            }
            (1, MESSAGE_TYPE_SET_TARGET) => {
                let mut pm = payload.to_vec();
                let tgt = SetTarget::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetTarget: {:?}", e)
                    ))?;
                let mut target_bytes = [0u8; 32];
                if tgt.maximum_target.to_bytes(&mut target_bytes).is_ok() {
                    self.current_target = target_bytes;
                }
                tracing::info!("target update on channel {}", tgt.channel_id);
            }
            (1, MESSAGE_TYPE_MINING_SET_NEW_PREV_HASH) => {
                let mut pm = payload.to_vec();
                let prev = SetNewPrevHash::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetNewPrevHash: {:?}", e)
                    ))?;
                let mut prev_bytes = [0u8; 32];
                if prev.prev_hash.to_bytes(&mut prev_bytes).is_ok() {
                    self.prev_hash = prev_bytes;
                }
                tracing::info!("new prev hash: channel={} job={}", prev.channel_id, prev.job_id);
            }
            (1, MESSAGE_TYPE_SET_CUSTOM_MINING_JOB) => {
                let mut pm = payload.to_vec();
                let job = SetCustomMiningJob::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetCustomMiningJob: {:?}", e)
                    ))?;
                tracing::info!("custom job: channel={} request={}", job.channel_id, job.request_id);
            }
            (1, MESSAGE_TYPE_SET_CUSTOM_MINING_JOB_SUCCESS) => {
                let mut pm = payload.to_vec();
                let _ack = SetCustomMiningJobSuccess::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetCustomMiningJobSuccess: {:?}", e)
                    ))?;
                tracing::info!("custom job request accepted");
            }
            (1, MESSAGE_TYPE_SET_CUSTOM_MINING_JOB_ERROR) => {
                let mut pm = payload.to_vec();
                let err = SetCustomMiningJobError::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetCustomMiningJobError: {:?}", e)
                    ))?;
                tracing::warn!("custom job rejected: channel={} code={:?}", err.channel_id, err.error_code);
            }
            (1, MESSAGE_TYPE_SET_GROUP_CHANNEL) => {
                let mut pm = payload.to_vec();
                let grp = SetGroupChannel::from_bytes(&mut pm)
                    .map_err(|e| super::super::super::error::Error::Stratum(
                        format!("SetGroupChannel: {:?}", e)
                    ))?;
                tracing::info!("group channel: id={}", grp.group_channel_id);
            }
            (1, MESSAGE_TYPE_SUBMIT_SHARES_SUCCESS) => {
                self.stats.shares_accepted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                tracing::info!("share accepted (SV2)");
            }
            _ => tracing::debug!("unhandled SV2 msg: ext={} type={}", ext_type, msg_type),
        }
        Ok(())
    }

    /// Submit a share to the pool.
    async fn send_share(
        &self,
        share: &Share,
        encoder: &mut NoiseEncoder<RawMessage>,
        state: &mut State,
        stream: &mut TcpStream,
    ) -> Result<(), super::super::super::error::Error> {
        let submit = SubmitSharesStandard {
            channel_id: self.channel_id,
            sequence_number: 0,
            job_id: share.job_id.parse::<u32>().unwrap_or(0),
            nonce: u32::from_le_bytes(share.nonce),
            ntime: 0,
            version: 0,
        };

        let mut buf = vec![0u8; submit.get_size()];
        submit.to_bytes(&mut buf)
            .map_err(|e| super::super::super::error::Error::Stratum(format!("serialize share: {:?}", e)))?;

        let sv2 = Sv2Frame::<RawMessage, Slice>::from_message(
            RawMessage(buf),
            MESSAGE_TYPE_SUBMIT_SHARES_STANDARD,
            EXT_TYPE_MINING,
            true,
        ).ok_or_else(|| super::super::super::error::Error::Stratum("share frame".into()))?;
        let item = Frame::Sv2(sv2);
        let enc = encoder.encode(item, state)
            .map_err(|e| super::super::super::error::Error::Stratum(format!("encode share: {e}")))?;
        stream.write_all(enc.as_ref()).await
            .map_err(|e| super::super::super::error::Error::Stratum(format!("write share: {e}")))?;

        if share.is_devfee {
            self.stats.shares_devfee.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::info!("submitted dev fee share (SV2): job={}", share.job_id);
        } else {
            tracing::info!("submitted share (SV2): job={}", share.job_id);
        }
        Ok(())
    }

    fn next_request_id(&mut self) -> u32 {
        let id = self.request_id;
        self.request_id += 1;
        id
    }
}
