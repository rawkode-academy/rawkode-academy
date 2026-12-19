package talos

import (
	"context"
	"crypto/tls"
	"net"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	talosx509 "github.com/siderolabs/crypto/x509"
	machineapi "github.com/siderolabs/talos/pkg/machinery/api/machine"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials"
)

type maintenancePeer struct {
	machineapi.UnimplementedMachineServiceServer
	applied atomic.Int32
}

func (p *maintenancePeer) ApplyConfiguration(context.Context, *machineapi.ApplyConfigurationRequest) (*machineapi.ApplyConfigurationResponse, error) {
	p.applied.Add(1)
	return &machineapi.ApplyConfigurationResponse{}, nil
}

func TestMaintenancePeerPinBeforeApply(t *testing.T) {
	// Reuse a throwaway certificate on an isolated gRPC service.
	fixture := httptest.NewTLSServer(nil)
	fixture.Close()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	server := grpc.NewServer(grpc.Creds(credentials.NewTLS(&tls.Config{Certificates: fixture.TLS.Certificates})))
	peer := &maintenancePeer{}
	machineapi.RegisterMachineServiceServer(server, peer)
	go server.Serve(listener)
	defer server.Stop()
	address := listener.Addr().String()
	pin := talosx509.SPKIFingerprint(fixture.Certificate())
	wrong := append(talosx509.Fingerprint(nil), pin...)
	wrong[0] ^= 1
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	probe, err := maintenanceConnection(address, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer probe.Close()
	if err := probe.ApplyConfig(ctx, []byte("fixture")); err == nil {
		t.Fatal("probe can apply")
	}
	for _, value := range []string{"", "malformed", wrong.String(), pin.String()} {
		client, err := NewMaintenanceClient(address, value)
		if err == nil {
			err = client.ApplyConfig(ctx, []byte("fixture"))
			client.Close()
		}
		if (err == nil) != (value == pin.String()) {
			t.Fatalf("incorrect maintenance acceptance: %v", err)
		}
		if value != pin.String() && peer.applied.Load() != 0 {
			t.Fatal("unverified peer received config")
		}
	}
	if peer.applied.Load() != 1 {
		t.Fatal("verified peer did not receive config")
	}
}
