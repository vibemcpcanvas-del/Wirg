import pytest

from mock_harness import (
    AuthorityState,
    ControlAuthority,
    MockClock,
    MockObservation,
    RecordingKeyboard,
)


def make_authority():
    clock = MockClock()
    checkpoints = []
    authority = ControlAuthority(clock, lambda: checkpoints.append("saved"))
    return clock, authority, checkpoints


def test_only_armed_authority_can_dispatch_to_the_recording_adapter():
    clock, authority, _ = make_authority()
    keyboard = RecordingKeyboard()

    assert authority.state is AuthorityState.DISARMED
    assert authority.active is False
    assert authority.dispatch("WAIT", keyboard) is False
    assert keyboard.actions == []

    assert authority.arm() is True
    assert authority.active is True
    assert authority.dispatch("WAIT", keyboard) is True
    assert keyboard.actions == ["WAIT"]

    authority.human_input()
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    assert authority.active is False
    assert authority.dispatch("TELEPORT", keyboard) is False
    assert keyboard.actions == ["WAIT"]

    clock.advance(4.0)
    authority.advance_timers()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN
    assert authority.active is False
    assert authority.dispatch("TELEPORT", keyboard) is False

    clock.advance(0.5)
    authority.advance_timers()
    assert authority.state is AuthorityState.ARMED
    assert authority.active is True


def test_human_activity_restarts_the_four_second_quiet_period():
    clock, authority, _ = make_authority()
    authority.arm()
    authority.human_input()

    clock.advance(3.0)
    authority.human_input()
    clock.advance(3.999)
    authority.advance_timers()
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    assert authority.active is False

    clock.advance(0.001)
    authority.advance_timers()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN


def test_new_human_input_during_cooldown_returns_to_debounce():
    clock, authority, _ = make_authority()
    authority.arm()
    authority.human_input()
    clock.advance(4.0)
    authority.advance_timers()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN

    authority.human_input()
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    assert authority.active is False


@pytest.mark.parametrize(
    "prepare",
    [
        lambda authority, clock: None,
        lambda authority, clock: authority.arm(),
        lambda authority, clock: (authority.arm(), authority.human_input()),
        lambda authority, clock: (
            authority.arm(),
            authority.human_input(),
            clock.advance(4.0),
            authority.advance_timers(),
        ),
    ],
    ids=["disarmed", "armed", "debounce", "cooldown"],
)
def test_shutdown_is_terminal_and_checkpoints_once(prepare):
    clock, authority, checkpoints = make_authority()
    prepare(authority, clock)

    authority.shutdown()
    authority.shutdown()

    assert authority.state is AuthorityState.SHUTDOWN_CHECKPOINT
    assert authority.active is False
    assert authority.deadline is None
    assert authority.arm() is False
    assert checkpoints == ["saved"]
    assert authority.checkpoint_count == 1


def test_mock_observation_enforces_the_declared_dimensions():
    valid = MockObservation(
        state=(0.0,) * 14,
        time_series=((0.0,) * 17,) * 20,
    )
    valid.validate()

    with pytest.raises(ValueError, match="14 values"):
        MockObservation((0.0,) * 13, valid.time_series).validate()

    with pytest.raises(ValueError, match="20 samples"):
        MockObservation(valid.state, valid.time_series[:-1]).validate()

    with pytest.raises(ValueError, match="17 values"):
        malformed_rows = ((0.0,) * 16,) + valid.time_series[1:]
        MockObservation(valid.state, malformed_rows).validate()
