#
# "make all" to build necessary executables.
#
# Build with zefirdb (default):  make all
# Build with system sqlite3:   make all BACKEND=sqlite
#

BACKEND ?= zefirdb

ZEFIRDB_ROOT ?=	../../..
ZEFIRDB_INC=	$(ZEFIRDB_ROOT)/bindings/c/include
ZEFIRDB_PROFILE ?= release
ZEFIRDB_LIB=	$(ZEFIRDB_ROOT)/target/$(ZEFIRDB_PROFILE)

ifeq ($(BACKEND),zefirdb)
  LIBS=		-lrt -L$(ZEFIRDB_LIB) -lzefirdb_sqlite3 -lpthread -lm -ldl
  RPATH=	-Wl,-rpath,$(shell realpath $(ZEFIRDB_LIB))
  INC=		-I. -I$(ZEFIRDB_INC)
  SUFFIX=
  DB_NAME=	tpcc.db
else
  LIBS=		-lrt -lsqlite3 -lpthread -lm
  RPATH=
  INC=		-I.
  SUFFIX=	-sqlite
  DB_NAME=	tpcc-sqlite.db
endif

#DEFS=		-DDEBUG

CFLAGS=		-w -O3 -g -std=gnu11 -fcommon -DDB_PATH='"$(DB_NAME)"'

TRANSACTIONS=	neword.o payment.o ordstat.o delivery.o slev.o
OBJS=		main.o spt_proc.o driver.o support.o sequence.o rthist.o sb_percentile.o $(TRANSACTIONS)

.SUFFIXES:
.SUFFIXES: .o .c

.c.o:
	$(CC) $(CFLAGS) $(INC) $(DEFS) -c $*.c

all: ../tpcc_load$(SUFFIX) ../tpcc_start$(SUFFIX)

../tpcc_load$(SUFFIX) : load.o support.o
	$(CC) load.o support.o $(LIBS) $(RPATH) -o $@

../tpcc_start$(SUFFIX) : $(OBJS)
	$(CC) $(OBJS) $(LIBS) $(RPATH) -o $@

zefirdb:
	cd $(ZEFIRDB_ROOT) && cargo build -p zefirdb_sqlite3 --quiet $(if $(filter release,$(ZEFIRDB_PROFILE)),--release,)

load: ../tpcc_load$(SUFFIX)
	cd .. && rm -f $(DB_NAME) $(DB_NAME)-wal $(DB_NAME)-shm $(DB_NAME)-journal \
		&& sqlite3 $(DB_NAME) < create_table_sqlite.sql \
		&& sqlite3 $(DB_NAME) < add_fkey_idx_sqlite.sql \
		&& ./tpcc_load$(SUFFIX) -w $(or $(WAREHOUSES),1)

bench: ../tpcc_start$(SUFFIX)
	cd .. && ./tpcc_start$(SUFFIX) \
		-w $(or $(WAREHOUSES),1) \
		-c $(or $(CONNECTIONS),1) \
		-r $(or $(WARMUP),5) \
		-l $(or $(MEASURE),30) \
		-i $(or $(INTERVAL),1)

clean :
	rm -f *.o
