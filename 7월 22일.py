"""Compatibility entrypoint for the modular Adaptive Runner application."""

from adaptive_runner.application import main
from adaptive_runner.config import ACTIONS
from adaptive_runner.environment import GameEnv, RunnerGameState
from adaptive_runner.learning import DualStreamFusionNet, DualStreamOnlineAgent

__all__ = [
    "ACTIONS",
    "DualStreamFusionNet",
    "DualStreamOnlineAgent",
    "GameEnv",
    "RunnerGameState",
    "main",
]


if __name__ == "__main__":
    main()
