# The app's side of the push module. The notification service extension
# compiles Shared/ itself (plugin/index.js copies it in), and Package.swift
# runs the tests.
Pod::Spec.new do |s|
  s.name           = 'ArakunPush'
  s.version        = '1.0.0'
  s.summary        = 'Push keys for Arakun, shared with its notification service extension'
  s.author         = 'Arakun'
  s.license        = 'AGPL-3.0'
  s.homepage       = 'https://github.com/ArakunAI/arakun'
  s.platforms      = { :ios => '17.0' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks   = 'ActivityKit'
  s.source_files = 'ArakunPushModule.swift', 'ArakunLiveModule.swift', 'Shared/**/*.swift'
end
